//! Shipyard values for one unit before and after the owner's research and rules.
use super::combat::{apply_bonuses, battle_rules};
use crate::{premium_bonuses, Database, DbResult, GameplayOrderContext};
use game_combat::{modified_strength, CombatRules, Combatant};
use game_economy::{Technology, Unit, UnitClass};
use game_fleet::movement::{ship_movement, DriveLevels};

pub struct UnitModifiers {
    side: Combatant,
    rules: CombatRules,
    drives: DriveLevels,
    speed_milli: i32,
    fuel_milli: i32,
}

impl Database {
    pub async fn shipyard_modifiers(
        &self,
        context: &GameplayOrderContext,
    ) -> DbResult<UnitModifiers> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        let settings = crate::config::load_balance_for(&**client, Some(context.planet.universe_id))
            .await
            .map_err(|e| e.to_string())?;
        let owner = context
            .planet
            .user_id
            .parse::<i32>()
            .map_err(|e| e.to_string())?;
        let bonuses = premium_bonuses(&**client, owner)
            .await
            .map_err(|e| e.to_string())?;
        let mut side = Combatant::default();
        apply_bonuses(&mut side, &bonuses);
        side.technology.weapons = context.research_level(Technology::WeaponsTechnology);
        side.technology.shielding = context.research_level(Technology::ShieldingTechnology);
        side.technology.armour = context.research_level(Technology::ArmourTechnology);
        side.cargo_multiplier_milli = settings.fleet.cargo_multiplier_milli as u32;
        Ok(UnitModifiers {
            side,
            rules: battle_rules(&settings.combat, 0.0).map_err(|e| e.to_string())?,
            drives: DriveLevels {
                combustion: context.research_level(Technology::CombustionDrive),
                impulse: context.research_level(Technology::ImpulseDrive),
                hyperspace: context.research_level(Technology::HyperspaceDrive),
            },
            speed_milli: settings.fleet.ship_speed_multiplier_milli,
            fuel_milli: settings.fleet.fuel_multiplier_milli,
        })
    }
}

#[derive(Debug, serde::Serialize)]
pub struct UnitValues {
    pub attack: f64,
    pub shield: f64,
    pub hull: f64,
    pub structure: f64,
    pub speed: i64,
    pub cargo: i64,
    /// Rate for one unit. Actual consumption depends on the route and fleet.
    pub fuel: f64,
}

impl UnitModifiers {
    pub fn base() -> Self {
        Self {
            speed_milli: 1000,
            fuel_milli: 1000,
            side: Combatant::default(),
            rules: CombatRules::default(),
            drives: DriveLevels::default(),
        }
    }

    pub fn rapid_fire(&self, unit: Unit) -> &'static [(Unit, u32)] {
        if self.rules.rapid_fire {
            unit.spec().rapid_fire
        } else {
            &[]
        }
    }

    pub fn values(&self, unit: Unit) -> DbResult<UnitValues> {
        let spec = unit.spec();
        // Interceptors cancel incoming missiles one for one. Only the damage
        // of a surviving interplanetary missile is scaled. Neither fights.
        if unit.class() == UnitClass::Missile {
            let attack = if unit == Unit::InterplanetaryMissile {
                modified_strength(
                    spec.weapon,
                    self.side.technology.weapons,
                    1000,
                    self.rules.weapon_multiplier_milli,
                ) as f64
                    / 1000.0
            } else {
                spec.weapon
            };
            return Ok(UnitValues {
                attack,
                shield: spec.shield,
                hull: spec.hull(),
                structure: spec.structure as f64,
                speed: 0,
                cargo: 0,
                fuel: 0.0,
            });
        }
        let own = if unit.class() == UnitClass::Defence {
            self.side.defence_multiplier_milli
        } else {
            1000
        };
        let strength =
            |value, level, factor| modified_strength(value, level, own, factor) as f64 / 1000.0;
        let tech = self.side.technology;
        let hull_milli = modified_strength(
            spec.hull(),
            tech.armour,
            own,
            self.rules.hull_multiplier_milli,
        );
        let (speed, fuel) = if spec.is_mobile() {
            let movement =
                ship_movement(unit, self.drives, self.speed_milli).map_err(|e| e.to_string())?;
            (
                movement.speed,
                movement.fuel as f64 * f64::from(self.fuel_milli) / 1000.0,
            )
        } else {
            (0, 0.0)
        };
        Ok(UnitValues {
            attack: strength(
                spec.weapon,
                tech.weapons,
                self.rules.weapon_multiplier_milli,
            ),
            shield: strength(
                spec.shield,
                tech.shielding,
                self.rules.shield_multiplier_milli,
            ),
            hull: hull_milli as f64 / 1000.0,
            structure: hull_milli as f64 / 100.0,
            speed,
            cargo: game_combat::hold_space([(unit, 1)], self.side.cargo_multiplier_milli),
            fuel,
        })
    }
}
