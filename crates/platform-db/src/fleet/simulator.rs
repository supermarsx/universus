//! Battles that players try out (CMB-020). Nothing here is ever stored.
//!
//! The rules, the officers and the engine are those of real battles, from
//! [`super::combat`]. Only what is looked up there about the players is told by
//! the one who asks. The space dock, which can take ships out of the debris of a
//! real battle, is left out: it depends on the target's buildings.

use std::collections::BTreeMap;

use game_combat::{
    resolve_battle, Battle, BattleReport, CombatError, CombatRules, CombatTechnology, Combatant,
    PlanetStock,
};
use game_moon::mechanics::{moon_chance_percent, MoonRules};

use super::combat::{apply_bonuses, battle_rules, present};
use crate::{Database, PremiumBonuses};

/// Fleets on one side, with the garrison of the target.
pub const SIMULATED_FLEETS_PER_SIDE: usize = 10;
/// Units on one side. A battle of this size takes up to two seconds of one
/// processor.
pub const SIMULATED_UNITS_PER_SIDE: i64 = 1_000_000;

/// A fleet, or the garrison of the target.
#[derive(Debug, Clone, Default)]
pub struct SimulatedFleet {
    pub units: BTreeMap<String, i64>,
    pub technology: CombatTechnology,
    /// What is in the holds already.
    pub cargo: i64,
    /// The officers its owner has.
    pub admiral: bool,
    pub engineer: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SimulatedBattle {
    pub attackers: Vec<SimulatedFleet>,
    /// First the garrison of the target, then the fleets of allies that hold
    /// there.
    pub defenders: Vec<SimulatedFleet>,
    pub stock: PlanetStock,
    /// Whether the owner of the target has the booster that protects it.
    pub protection: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SimulationError {
    Invalid(String),
    TooLarge(String),
    Database(String),
}

impl std::fmt::Display for SimulationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(text) | Self::TooLarge(text) => f.write_str(text),
            Self::Database(error) => write!(f, "database error: {error}"),
        }
    }
}

impl std::error::Error for SimulationError {}

impl From<CombatError> for SimulationError {
    fn from(error: CombatError) -> Self {
        Self::Invalid(error.to_string())
    }
}

/// Chosen by the server: with a seed of their own, players could look for a lucky
/// one and believe in it.
pub fn random_battle_seed() -> [u8; 32] {
    rand::random()
}

/// A battle with everything that decides it, except the seed.
#[derive(Debug, Clone)]
pub struct PreparedBattle {
    pub battle: Battle,
    pub rules: CombatRules,
    moon: MoonRules,
}

impl PreparedBattle {
    /// Takes a moment for large fleets, so not on a thread that serves others.
    pub fn fight(&self, seed: &[u8; 32]) -> Result<BattleReport, SimulationError> {
        Ok(resolve_battle(&self.battle, &self.rules, seed)?)
    }

    /// The chance in percent that the debris forms a moon.
    pub fn moon_chance(&self, report: &BattleReport) -> i32 {
        moon_chance_percent(report.debris.metal, report.debris.crystal, &self.moon)
    }
}

impl SimulatedBattle {
    /// The participants, without their officers. Needs no database, so that a
    /// request that is refused costs nothing.
    pub fn check(&self) -> Result<Battle, SimulationError> {
        Ok(Battle {
            attackers: side(&self.attackers, |_| false)?,
            defenders: side(&self.defenders, |index| index == 0)?,
            stock: self.stock,
        })
    }
}

fn side(
    fleets: &[SimulatedFleet],
    can_have_defences: impl Fn(usize) -> bool,
) -> Result<Vec<Combatant>, SimulationError> {
    if fleets.is_empty() {
        return Err(SimulationError::Invalid(
            "a battle needs an attacker and a defender".to_string(),
        ));
    }
    if fleets.len() > SIMULATED_FLEETS_PER_SIDE {
        return Err(SimulationError::TooLarge(format!(
            "more than {SIMULATED_FLEETS_PER_SIDE} fleets on one side"
        )));
    }
    let mut total = 0_i64;
    let mut side = Vec::with_capacity(fleets.len());
    for (index, fleet) in fleets.iter().enumerate() {
        let combatant =
            Combatant::from_names(fleet.technology, present(&fleet.units), fleet.cargo)?;
        for (unit, count) in &combatant.units {
            if !can_have_defences(index) && !unit.spec().is_mobile() {
                return Err(CombatError::CannotAttack(*unit).into());
            }
            total = total.saturating_add(*count);
        }
        side.push(combatant);
    }
    if total > SIMULATED_UNITS_PER_SIDE {
        return Err(SimulationError::TooLarge(format!(
            "more than {SIMULATED_UNITS_PER_SIDE} units on one side"
        )));
    }
    Ok(side)
}

impl Database {
    /// The battle under the settings of this moment.
    pub async fn prepare_simulation(
        &self,
        wanted: &SimulatedBattle,
    ) -> Result<PreparedBattle, SimulationError> {
        self.prepare_simulation_in(wanted, None).await
    }

    /// The simulator and the battle resolver apply the same universe rules.
    pub async fn prepare_simulation_in(
        &self,
        wanted: &SimulatedBattle,
        universe_id: Option<i64>,
    ) -> Result<PreparedBattle, SimulationError> {
        let mut battle = wanted.check()?;
        let client = self.pool.get().await.map_err(failed)?;
        let settings = crate::config::load_balance_for(&**client, universe_id)
            .await
            .map_err(failed)?;
        let bought = client
            .query_one(
                "SELECT COALESCE(MAX((effects->>'ship_losses')::DOUBLE PRECISION)
                            FILTER (WHERE code = 'officer-admiral'), 0) AS ship_losses,
                        COALESCE(MAX((effects->>'defence')::DOUBLE PRECISION)
                            FILTER (WHERE code = 'officer-engineer'), 0) AS defence,
                        COALESCE(MAX((effects->>'protection')::DOUBLE PRECISION)
                            FILTER (WHERE code = 'booster-protection'), 0) AS protection
                 FROM premium_items",
                &[],
            )
            .await
            .map_err(failed)?;
        let when = |has: bool, effect: &str| {
            if has {
                bought.get::<_, f64>(effect)
            } else {
                0.0
            }
        };
        let fleets = wanted.attackers.iter().chain(&wanted.defenders);
        let combatants = battle.attackers.iter_mut().chain(&mut battle.defenders);
        for (fleet, combatant) in fleets.zip(combatants) {
            combatant.cargo_multiplier_milli = u32::try_from(settings.fleet.cargo_multiplier_milli)
                .map_err(|_| failed("the cargo multiplier is negative"))?;
            apply_bonuses(
                combatant,
                &PremiumBonuses {
                    ship_losses_percent: when(fleet.admiral, "ship_losses"),
                    defence_percent: when(fleet.engineer, "defence"),
                    ..PremiumBonuses::default()
                },
            );
        }
        // The garrison has no holds that count, in a real battle neither.
        if let Some(garrison) = battle.defenders.first_mut() {
            garrison.cargo_multiplier_milli = Combatant::default().cargo_multiplier_milli;
        }
        let rules = battle_rules(&settings.combat, when(wanted.protection, "protection"))
            .map_err(failed)?;
        Ok(PreparedBattle {
            battle,
            rules,
            moon: settings.moon,
        })
    }
}

fn failed(error: impl std::fmt::Display) -> SimulationError {
    SimulationError::Database(error.to_string())
}
