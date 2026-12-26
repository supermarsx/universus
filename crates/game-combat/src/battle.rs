//! Public battle interface: who fights, under which settings, and the report.

use std::collections::BTreeMap;
use std::fmt;

use game_economy::{RulesError, Unit, UnitClass};
use serde::{Deserialize, Serialize};

use crate::engine::{self, Fight, Group, Limits, SideLog};
use crate::rng::BattleRng;

/// Highest accepted value of [`CombatRules::max_rounds`].
pub const MAX_ROUNDS: u32 = 20;
/// Highest accepted technology level.
pub const MAX_TECHNOLOGY_LEVEL: i32 = 1_000;
/// Largest accepted side. Keeps every total in the report inside an `i64`.
pub const MAX_UNITS_PER_SIDE: i64 = 1_000_000_000_000;

/// Highest accepted strength multiplier, in thousandths.
pub const MAX_STRENGTH_MULTIPLIER_MILLI: u32 = 10_000;
/// Highest accepted hold multiplier, in thousandths.
pub const MAX_CARGO_MULTIPLIER_MILLI: u32 = 100_000;
/// A multiplier that changes nothing.
const NEUTRAL_MILLI: u32 = 1_000;

/// All of something, in basis points (hundredths of a percent).
const WHOLE: u32 = 10_000;

/// Resources looted by the attacker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Loot {
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
}

/// Debris field created from destroyed ships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Debris {
    pub metal: i64,
    pub crystal: i64,
}

/// Combat research of one participant. Each level adds 10%.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CombatTechnology {
    pub weapons: i32,
    pub shielding: i32,
    pub armour: i32,
}

/// One participant: an attacking fleet, the planet with its garrison and
/// defences, or an allied fleet holding there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Combatant {
    pub technology: CombatTechnology,
    pub units: BTreeMap<Unit, i64>,
    /// Hold space already in use, which loot cannot fill. Ignored for
    /// defenders.
    pub cargo_loaded: i64,
    /// Hold space of this fleet's ships in thousandths of the table value, as
    /// it was when the fleet was launched.
    #[serde(default = "neutral_milli")]
    pub cargo_multiplier_milli: u32,
    /// Weapons, shields and hulls of this participant's defences, in
    /// thousandths, on top of [`CombatRules`].
    #[serde(default = "neutral_milli")]
    pub defence_multiplier_milli: u32,
    /// Basis points of the lost ships that come through after all, if anything
    /// of this participant is left.
    #[serde(default)]
    pub ships_saved: u32,
}

const fn neutral_milli() -> u32 {
    NEUTRAL_MILLI
}

impl Default for Combatant {
    fn default() -> Self {
        Self {
            technology: CombatTechnology::default(),
            units: BTreeMap::new(),
            cargo_loaded: 0,
            cargo_multiplier_milli: NEUTRAL_MILLI,
            defence_multiplier_milli: NEUTRAL_MILLI,
            ships_saved: 0,
        }
    }
}

impl Combatant {
    /// Build a participant from database or request names. An unknown name is
    /// an error. Repeated spellings of the same unit are added up.
    pub fn from_names<'a>(
        technology: CombatTechnology,
        units: impl IntoIterator<Item = (&'a str, i64)>,
        cargo_loaded: i64,
    ) -> Result<Self, CombatError> {
        let mut counts = BTreeMap::new();
        for (name, count) in units {
            let unit = Unit::parse(name)?;
            if count < 0 {
                return Err(CombatError::NegativeCount(unit.key().to_string()));
            }
            let total = counts.entry(unit).or_insert(0_i64);
            *total = total.checked_add(count).ok_or(CombatError::TooManyUnits)?;
        }
        Ok(Self {
            technology,
            units: counts,
            cargo_loaded,
            ..Self::default()
        })
    }
}

/// Resources lying at the target, before looting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanetStock {
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
}

/// Everything a battle depends on, except the settings and the seed.
///
/// The order of combatants influences which random numbers they get, so a
/// replay must list them in the same order; sort them by fleet id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Battle {
    pub attackers: Vec<Combatant>,
    pub defenders: Vec<Combatant>,
    pub stock: PlanetStock,
}

/// Combat settings. Shares are in basis points: 10,000 is all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CombatRules {
    pub max_rounds: u32,
    pub rapid_fire: bool,
    /// Share of each resource a winning attacker may take.
    pub loot_share: u32,
    /// Share of a destroyed ship's metal that becomes debris.
    pub debris_metal_share: u32,
    /// Share of a destroyed ship's crystal that becomes debris.
    pub debris_crystal_share: u32,
    /// Chance of each destroyed defence to be rebuilt for free.
    pub defence_rebuild_chance: u32,
    /// Weapon strength of every unit, in thousandths of its normal value.
    pub weapon_multiplier_milli: u32,
    /// Shield strength of every unit, in thousandths. 0 means no shields.
    pub shield_multiplier_milli: u32,
    /// Hull strength of every unit, in thousandths. At least 100.
    pub hull_multiplier_milli: u32,
}

impl Default for CombatRules {
    fn default() -> Self {
        Self {
            max_rounds: 6,
            rapid_fire: true,
            loot_share: 5_000,
            debris_metal_share: 3_000,
            debris_crystal_share: 3_000,
            defence_rebuild_chance: 7_000,
            weapon_multiplier_milli: NEUTRAL_MILLI,
            shield_multiplier_milli: NEUTRAL_MILLI,
            hull_multiplier_milli: NEUTRAL_MILLI,
        }
    }
}

impl CombatRules {
    fn validate(&self) -> Result<(), CombatError> {
        if self.max_rounds == 0 || self.max_rounds > MAX_ROUNDS {
            return Err(CombatError::InvalidSetting("max_rounds"));
        }
        for (name, share) in [
            ("loot_share", self.loot_share),
            ("debris_metal_share", self.debris_metal_share),
            ("debris_crystal_share", self.debris_crystal_share),
            ("defence_rebuild_chance", self.defence_rebuild_chance),
        ] {
            if share > WHOLE {
                return Err(CombatError::InvalidSetting(name));
            }
        }
        for (name, multiplier, least) in [
            ("weapon_multiplier", self.weapon_multiplier_milli, 0),
            ("shield_multiplier", self.shield_multiplier_milli, 0),
            // The weakest hull stays far above zero.
            ("hull_multiplier", self.hull_multiplier_milli, 100),
        ] {
            if !(least..=MAX_STRENGTH_MULTIPLIER_MILLI).contains(&multiplier) {
                return Err(CombatError::InvalidSetting(name));
            }
        }
        Ok(())
    }
}

/// Convert a setting stored as a fraction, such as `0.3`, to basis points.
pub fn basis_points(fraction: f64) -> Result<u32, CombatError> {
    if (0.0..=1.0).contains(&fraction) {
        Ok((fraction * f64::from(WHOLE)).round() as u32)
    } else {
        Err(CombatError::InvalidSetting("fraction"))
    }
}

/// Convert a strength setting stored as a factor, such as `1.5`, to
/// thousandths.
pub fn strength_multiplier_milli(factor: f64) -> Result<u32, CombatError> {
    let milli = factor * f64::from(NEUTRAL_MILLI);
    if (0.0..=f64::from(MAX_STRENGTH_MULTIPLIER_MILLI)).contains(&milli) {
        Ok(milli.round() as u32)
    } else {
        Err(CombatError::InvalidSetting("multiplier"))
    }
}

/// Hold space of these ships, with the multiplier their fleet was launched
/// with.
pub fn hold_space(
    ships: impl IntoIterator<Item = (Unit, i64)>,
    cargo_multiplier_milli: u32,
) -> i64 {
    let table: i128 = ships
        .into_iter()
        .map(|(unit, count)| i128::from(unit.spec().cargo) * i128::from(count.max(0)))
        .sum();
    let space = table * i128::from(cargo_multiplier_milli) / i128::from(NEUTRAL_MILLI);
    i64::try_from(space).unwrap_or(i64::MAX)
}

/// Why a battle was refused. Nothing is resolved in that case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CombatError {
    UnknownUnit(String),
    /// Missiles, defences and satellites cannot be in an attacking fleet.
    CannotAttack(Unit),
    NegativeCount(String),
    TooManyUnits,
    InvalidTechnology(i32),
    InvalidCargo(i64),
    InvalidStock,
    InvalidSetting(&'static str),
}

impl fmt::Display for CombatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownUnit(name) => write!(f, "unknown unit in battle: {name}"),
            Self::CannotAttack(unit) => write!(f, "{unit} cannot be part of an attacking fleet"),
            Self::NegativeCount(name) => write!(f, "negative number of {name} in battle"),
            Self::TooManyUnits => {
                write!(
                    f,
                    "more than {MAX_UNITS_PER_SIDE} units on one side of a battle"
                )
            }
            Self::InvalidTechnology(level) => {
                write!(f, "combat technology level {level} is out of range")
            }
            Self::InvalidCargo(cargo) => write!(f, "invalid cargo in battle: {cargo}"),
            Self::InvalidStock => write!(f, "negative resources at the battle's target"),
            Self::InvalidSetting(name) => write!(f, "combat setting {name} is out of range"),
        }
    }
}

impl std::error::Error for CombatError {}

impl From<RulesError> for CombatError {
    fn from(error: RulesError) -> Self {
        match error {
            RulesError::UnknownUnit(name) => Self::UnknownUnit(name),
            other => Self::UnknownUnit(other.to_string()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BattleOutcome {
    Attacker,
    /// Also when the attacker never had a unit.
    Defender,
    /// Both sides still have units after the last round, or both were wiped
    /// out in the same round.
    Draw,
}

/// One unit type of one participant. `lost == start - survived` always.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitOutcome {
    pub start: i64,
    pub survived: i64,
    pub lost: i64,
    /// Destroyed defences rebuilt for free. The location ends up with
    /// `survived + rebuilt`.
    pub rebuilt: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CombatantReport {
    pub technology: CombatTechnology,
    /// Units that took part. Missiles are left out.
    pub units: BTreeMap<Unit, UnitOutcome>,
    /// Hold space of the surviving ships. For an attacker this can be below
    /// the cargo loaded, in which case the excess went down with the ships.
    pub cargo_capacity: i64,
    /// This participant's part of the loot. Zero for defenders.
    pub loot: Loot,
}

/// One side during one round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SideRound {
    /// Units at the start of the round, per combatant in input order.
    pub forces: Vec<BTreeMap<Unit, i64>>,
    pub shots: i64,
    /// Strength of all shots fired, bounced ones included.
    pub firepower: i64,
    /// Damage this side's shields absorbed.
    pub absorbed: i64,
    pub lost: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BattleRound {
    pub number: u32,
    pub attackers: SideRound,
    pub defenders: SideRound,
}

/// Result of [`resolve_battle`]. Never contains the seed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BattleReport {
    pub outcome: BattleOutcome,
    pub rounds: Vec<BattleRound>,
    /// In input order, as are the defenders.
    pub attackers: Vec<CombatantReport>,
    pub defenders: Vec<CombatantReport>,
    /// Total loot; the attackers' parts add up to it.
    pub loot: Loot,
    pub debris: Debris,
    /// The battle was too large to track every unit, so groups were
    /// represented by samples.
    pub sampled: bool,
}

/// Resolve a battle.
///
/// The same battle, rules and seed always give the same report. Errors come
/// from the input only and are reported before anything is simulated.
pub fn resolve_battle(
    battle: &Battle,
    rules: &CombatRules,
    seed: &[u8; 32],
) -> Result<BattleReport, CombatError> {
    resolve_with_limits(battle, rules, seed, &Limits::default())
}

pub(crate) fn resolve_with_limits(
    battle: &Battle,
    rules: &CombatRules,
    seed: &[u8; 32],
    limits: &Limits,
) -> Result<BattleReport, CombatError> {
    rules.validate()?;
    let stock = &battle.stock;
    if stock.metal < 0 || stock.crystal < 0 || stock.deuterium < 0 {
        return Err(CombatError::InvalidStock);
    }
    let attack = Lineup::new(&battle.attackers, true)?;
    let defence = Lineup::new(&battle.defenders, false)?;

    let mut rng = BattleRng::from_seed(seed);
    let fight = engine::fight(
        &attack.groups(&defence, rules),
        &defence.groups(&attack, rules),
        rules.max_rounds,
        limits,
        &mut rng,
    );

    let outcome = outcome(&fight);
    let mut attackers = attack.report(&fight.attackers_left, None);
    let defenders = defence.report(
        &fight.defenders_left,
        Some((rules.defence_rebuild_chance, &mut rng)),
    );
    let mut loot = NO_LOOT;
    if outcome == BattleOutcome::Attacker {
        let free: Vec<i64> = attackers
            .iter()
            .zip(&battle.attackers)
            .map(|(report, combatant)| (report.cargo_capacity - combatant.cargo_loaded).max(0))
            .collect();
        for (report, part) in attackers
            .iter_mut()
            .zip(share_loot(stock, rules.loot_share, &free))
        {
            loot.metal += part.metal;
            loot.crystal += part.crystal;
            loot.deuterium += part.deuterium;
            report.loot = part;
        }
    }
    let debris = debris(attackers.iter().chain(&defenders), &[], rules);
    let rounds = fight
        .rounds
        .iter()
        .zip(1..)
        .map(|((attacking, defending), number)| BattleRound {
            number,
            attackers: attack.round(attacking),
            defenders: defence.round(defending),
        })
        .collect();

    Ok(BattleReport {
        outcome,
        rounds,
        attackers,
        defenders,
        loot,
        debris,
        sampled: fight.sampled,
    })
}

pub(crate) fn outcome(fight: &Fight) -> BattleOutcome {
    let attackers: u64 = fight.attackers_left.iter().sum();
    let defenders: u64 = fight.defenders_left.iter().sum();
    match (attackers, defenders) {
        (0, 0) if !fight.rounds.is_empty() => BattleOutcome::Draw,
        (0, _) => BattleOutcome::Defender,
        (_, 0) => BattleOutcome::Attacker,
        _ => BattleOutcome::Draw,
    }
}

const NO_LOOT: Loot = Loot {
    metal: 0,
    crystal: 0,
    deuterium: 0,
};

/// A side's combatants, broken into groups of identical units.
struct Lineup {
    technologies: Vec<CombatTechnology>,
    cargo_multipliers: Vec<u32>,
    defence_multipliers: Vec<u32>,
    ships_saved: Vec<u32>,
    /// Combatant index, unit and count, in firing order.
    entries: Vec<(usize, Unit, i64)>,
}

impl Lineup {
    fn new(combatants: &[Combatant], attacking: bool) -> Result<Self, CombatError> {
        let mut entries = Vec::new();
        let mut total = 0_i64;
        for (index, combatant) in combatants.iter().enumerate() {
            let technology = &combatant.technology;
            for level in [technology.weapons, technology.shielding, technology.armour] {
                if !(0..=MAX_TECHNOLOGY_LEVEL).contains(&level) {
                    return Err(CombatError::InvalidTechnology(level));
                }
            }
            if attacking && combatant.cargo_loaded < 0 {
                return Err(CombatError::InvalidCargo(combatant.cargo_loaded));
            }
            if !(1..=MAX_CARGO_MULTIPLIER_MILLI).contains(&combatant.cargo_multiplier_milli) {
                return Err(CombatError::InvalidSetting("cargo_multiplier"));
            }
            if !(NEUTRAL_MILLI..=MAX_STRENGTH_MULTIPLIER_MILLI)
                .contains(&combatant.defence_multiplier_milli)
            {
                return Err(CombatError::InvalidSetting("defence_multiplier"));
            }
            if combatant.ships_saved > WHOLE {
                return Err(CombatError::InvalidSetting("ships_saved"));
            }
            for (&unit, &count) in &combatant.units {
                if count < 0 {
                    return Err(CombatError::NegativeCount(unit.key().to_string()));
                }
                if count > 0 && attacking && !unit.spec().is_mobile() {
                    return Err(CombatError::CannotAttack(unit));
                }
                if count == 0 || !unit.spec().fights() {
                    continue;
                }
                total = total
                    .checked_add(count)
                    .filter(|total| *total <= MAX_UNITS_PER_SIDE)
                    .ok_or(CombatError::TooManyUnits)?;
                entries.push((index, unit, count));
            }
        }
        Ok(Self {
            technologies: combatants.iter().map(|c| c.technology).collect(),
            cargo_multipliers: combatants
                .iter()
                .map(|c| c.cargo_multiplier_milli)
                .collect(),
            defence_multipliers: combatants
                .iter()
                .map(|c| c.defence_multiplier_milli)
                .collect(),
            ships_saved: combatants.iter().map(|c| c.ships_saved).collect(),
            entries,
        })
    }

    fn groups(&self, enemies: &Lineup, rules: &CombatRules) -> Vec<Group> {
        self.entries
            .iter()
            .map(|&(owner, unit, count)| {
                let spec = unit.spec();
                let technology = &self.technologies[owner];
                let own = match unit.class() {
                    UnitClass::Defence => self.defence_multipliers[owner],
                    _ => NEUTRAL_MILLI,
                };
                Group {
                    count: count as u64,
                    weapon: modified_strength(
                        spec.weapon,
                        technology.weapons,
                        own,
                        rules.weapon_multiplier_milli,
                    ),
                    shield: modified_strength(
                        spec.shield,
                        technology.shielding,
                        own,
                        rules.shield_multiplier_milli,
                    ),
                    hull: modified_strength(
                        spec.hull(),
                        technology.armour,
                        own,
                        rules.hull_multiplier_milli,
                    ),
                    rapid_fire: enemies
                        .entries
                        .iter()
                        .map(|(_, target, _)| match rules.rapid_fire {
                            true => u64::from(spec.rapid_fire_against(*target)),
                            false => 1,
                        })
                        .collect(),
                }
            })
            .collect()
    }

    fn report(
        &self,
        left: &[u64],
        mut rebuild: Option<(u32, &mut BattleRng)>,
    ) -> Vec<CombatantReport> {
        let mut reports: Vec<CombatantReport> = self
            .technologies
            .iter()
            .map(|technology| CombatantReport {
                technology: *technology,
                units: BTreeMap::new(),
                cargo_capacity: 0,
                loot: NO_LOOT,
            })
            .collect();
        let mut remains = vec![false; self.technologies.len()];
        for (&(owner, _, _), left) in self.entries.iter().zip(left) {
            remains[owner] |= *left > 0;
        }
        for (&(owner, unit, start), left) in self.entries.iter().zip(left) {
            let mut survived = *left as i64;
            let mut lost = start - survived;
            if remains[owner] && unit.spec().is_mobile() {
                let share = i128::from(self.ships_saved[owner]);
                let saved = (i128::from(lost) * share / i128::from(WHOLE)) as i64;
                survived += saved;
                lost -= saved;
            }
            let rebuilt = match &mut rebuild {
                Some((chance, rng)) if unit.class() == UnitClass::Defence => {
                    rng.binomial(lost as u64, u128::from(*chance), u128::from(WHOLE)) as i64
                }
                _ => 0,
            };
            let report = &mut reports[owner];
            report.units.insert(
                unit,
                UnitOutcome {
                    start,
                    survived,
                    lost,
                    rebuilt,
                },
            );
        }
        for (report, multiplier) in reports.iter_mut().zip(&self.cargo_multipliers) {
            let ships = report
                .units
                .iter()
                .map(|(unit, outcome)| (*unit, outcome.survived));
            report.cargo_capacity = hold_space(ships, *multiplier);
        }
        reports
    }

    fn round(&self, log: &SideLog) -> SideRound {
        let mut forces = vec![BTreeMap::new(); self.technologies.len()];
        for (&(owner, unit, _), count) in self.entries.iter().zip(&log.counts) {
            if *count > 0 {
                forces[owner].insert(unit, *count as i64);
            }
        }
        SideRound {
            forces,
            shots: log.shots as i64,
            firepower: points(log.fired),
            absorbed: points(log.absorbed),
            lost: log.lost as i64,
        }
    }
}

/// Thousandths of a point to whole points. Only the display totals of absurdly
/// large battles can reach the ceiling.
fn points(thousandths: u128) -> i64 {
    i64::try_from(thousandths / 1_000).unwrap_or(i64::MAX)
}

/// A table value with its technology bonus, in thousandths of a point. Table
/// values have at most two decimals and a level adds a tenth, so this is exact.
pub(crate) fn strength(base: f64, level: i32) -> u64 {
    let hundredths = (base * 100.0).round() as u64;
    hundredths * (10 + level as u64)
}

/// Combat strength in thousandths, including research, officer and universe
/// settings. Apply each multiplier separately, rounding down as in battle.
pub fn modified_strength(base: f64, level: i32, own: u32, universe: u32) -> u64 {
    scaled(
        scaled(strength(base, level.clamp(0, MAX_TECHNOLOGY_LEVEL)), own),
        universe,
    )
}

/// Apply a multiplier. With the neutral one nothing changes.
fn scaled(strength: u64, multiplier_milli: u32) -> u64 {
    (u128::from(strength) * u128::from(multiplier_milli) / u128::from(NEUTRAL_MILLI)) as u64
}

/// Split what may be taken over the attackers, in proportion to their free
/// hold space, and each part in proportion to what is still available.
pub(crate) fn share_loot(stock: &PlanetStock, share: u32, free: &[i64]) -> Vec<Loot> {
    let mut left = [stock.metal, stock.crystal, stock.deuterium]
        .map(|amount| i128::from(amount) * i128::from(share) / i128::from(WHOLE));
    let room: i128 = free.iter().map(|space| i128::from(*space)).sum();
    let total = left.iter().sum::<i128>().min(room);
    if total == 0 {
        return vec![NO_LOOT; free.len()];
    }

    let mut quotas: Vec<i128> = free
        .iter()
        .map(|space| total * i128::from(*space) / room)
        .collect();
    // Rounding leaves fewer units over than there are fleets with space.
    let mut rest = total - quotas.iter().sum::<i128>();
    for (quota, space) in quotas.iter_mut().zip(free) {
        if rest > 0 && *quota < i128::from(*space) {
            *quota += 1;
            rest -= 1;
        }
    }

    quotas
        .into_iter()
        .map(|quota| {
            let available: i128 = left.iter().sum();
            if quota == 0 || available == 0 {
                return NO_LOOT;
            }
            let mut taken = left.map(|amount| amount * quota / available);
            let mut rest = quota - taken.iter().sum::<i128>();
            for (taken, left) in taken.iter_mut().zip(&mut left) {
                let extra = rest.min(*left - *taken);
                *taken += extra;
                rest -= extra;
                *left -= *taken;
            }
            // Bounded by the stock, which is an i64.
            Loot {
                metal: taken[0] as i64,
                crystal: taken[1] as i64,
                deuterium: taken[2] as i64,
            }
        })
        .collect()
}

impl BattleReport {
    /// The debris field if these units, which count as lost, were salvaged
    /// whole and did not break up.
    pub fn debris_without(&self, saved: &[(Unit, i64)], rules: &CombatRules) -> Debris {
        debris(self.attackers.iter().chain(&self.defenders), saved, rules)
    }
}

fn debris<'a>(
    reports: impl Iterator<Item = &'a CombatantReport>,
    saved: &[(Unit, i64)],
    rules: &CombatRules,
) -> Debris {
    let lost = reports
        .flat_map(|report| &report.units)
        .map(|(unit, outcome)| (*unit, i128::from(outcome.lost)));
    let (metal, crystal) = lost
        .chain(
            saved
                .iter()
                .map(|(unit, count)| (*unit, -i128::from(*count))),
        )
        .filter(|(unit, _)| unit.spec().leaves_debris())
        .fold((0_i128, 0_i128), |(metal, crystal), (unit, count)| {
            let cost = unit.spec().cost;
            (
                metal + count * i128::from(cost.metal),
                crystal + count * i128::from(cost.crystal),
            )
        });
    // At most 2 * MAX_UNITS_PER_SIDE deathstars, so this can exceed an i64 only
    // for shares near 100% of battles nobody can afford.
    let part = |amount: i128, share: u32| {
        i64::try_from(amount * i128::from(share) / i128::from(WHOLE)).unwrap_or(i64::MAX)
    };
    Debris {
        metal: part(metal, rules.debris_metal_share),
        crystal: part(crystal, rules.debris_crystal_share),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strengths_are_exact_thousandths() {
        assert_eq!(strength(0.01, 0), 100 / 10);
        assert_eq!(strength(0.01, 1), 11);
        assert_eq!(strength(50.0, 0), 50_000);
        assert_eq!(strength(900_000.0, 13), 2_070_000_000);
        for unit in Unit::ALL {
            let spec = unit.spec();
            for base in [spec.weapon, spec.shield, spec.hull()] {
                let hundredths = base * 100.0;
                assert!((hundredths - hundredths.round()).abs() < 1e-6, "{unit}");
            }
        }
    }

    #[test]
    fn fractions_become_basis_points() {
        assert_eq!(basis_points(0.3), Ok(3_000));
        assert_eq!(basis_points(0.29), Ok(2_900));
        assert_eq!(basis_points(1.0), Ok(10_000));
        for bad in [-0.1, 1.1, f64::NAN, f64::INFINITY] {
            assert!(basis_points(bad).is_err());
        }
    }

    #[test]
    fn loot_is_shared_by_free_space_and_adds_up() {
        let stock = PlanetStock {
            metal: 1_000_001,
            crystal: 500_000,
            deuterium: 7,
        };
        // Plenty of room: half of each, rounded down.
        let parts = share_loot(&stock, 5_000, &[3_000_000]);
        assert_eq!(
            (parts[0].metal, parts[0].crystal, parts[0].deuterium),
            (500_000, 250_000, 3)
        );

        // Short of room: every unit of space is used, in proportion.
        let free = [30_001, 0, 9_999];
        let parts = share_loot(&stock, 5_000, &free);
        let sizes: Vec<i64> = parts
            .iter()
            .map(|p| p.metal + p.crystal + p.deuterium)
            .collect();
        assert_eq!(sizes, vec![30_001, 0, 9_999]);
        let metal: i64 = parts.iter().map(|p| p.metal).sum();
        assert!((26_660..=26_670).contains(&metal), "{metal}");

        // More fleets than resources.
        let tiny = PlanetStock {
            metal: 2,
            crystal: 2,
            deuterium: 0,
        };
        let parts = share_loot(&tiny, 5_000, &[5, 5, 5]);
        assert_eq!(parts.iter().map(|p| p.metal).sum::<i64>(), 1);
        assert_eq!(parts.iter().map(|p| p.crystal).sum::<i64>(), 1);
    }
}
