//! Catalog rows are independent of affordability, queue slots and prerequisites.
//! All levels compare the same site's technology, bonuses and work speeds.
use std::collections::BTreeMap;

use game_economy::{Building, Cost};
use game_moon::mechanics::{moon_fields, phalanx_reach, MoonRules};

use super::{
    quotes::level_price,
    settle::{calculate_resource_materialization, ResourceAccrualSnapshot},
    types::total_fields,
    GameplayOrderContext, MoonOrderContext,
};

pub struct PlanetBuildingContext {
    pub orders: GameplayOrderContext,
    pub(super) snapshot: ResourceAccrualSnapshot,
    pub(super) depot_per_hour: i64,
}

#[derive(Debug, serde::Serialize)]
pub struct BuildingLevel {
    pub level: i32,
    pub cost: Cost,
    pub seconds: i64,
    pub effects: BTreeMap<&'static str, f64>,
}

/// One planet at a fixed production mix, varying only the working Crawlers.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrawlerStep {
    pub active: i64,
    pub bonus: i64,
    pub power: f64,
    pub net_energy: i64,
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
}

impl PlanetBuildingContext {
    pub fn crawler_progression(&self) -> Result<Vec<CrawlerStep>, String> {
        self.snapshot.crawler_steps()
    }

    pub fn levels(&self, building: Building) -> Vec<BuildingLevel> {
        levels(&self.orders, building, Some(self), None)
    }
}

impl MoonOrderContext {
    pub fn levels(&self, building: Building) -> Vec<BuildingLevel> {
        levels(&self.orders, building, None, Some(&self.rules))
    }
}

fn levels(
    orders: &GameplayOrderContext,
    building: Building,
    planet: Option<&PlanetBuildingContext>,
    moon: Option<&MoonRules>,
) -> Vec<BuildingLevel> {
    use Building::*;
    let mut last = orders.building_level(building).saturating_add(5);
    if let (LunarBase, Some(rules)) = (building, moon) {
        last = last.min(rules.max_lunar_base);
    }
    // Stop at the first unrepresentable price or unsupported build time.
    (0..=last)
        .map_while(|level| {
            let (cost, seconds) = if level == 0 {
                (Cost::new(0, 0, 0), 0)
            } else {
                level_price(orders, building, level).ok()?
            };
            let mut effects = BTreeMap::new();
            let n = f64::from(level);
            match building {
                MetalMine | CrystalMine | DeuteriumSynthesizer | SolarPlant | FusionReactor => {
                    let snapshot = planet?.snapshot.at_capacity(building, level);
                    let output = calculate_resource_materialization(snapshot).ok()?;
                    let rates = output.full_per_hour;
                    let mine = match building {
                        MetalMine => Some(("metalPerHour", rates.metal, 0)),
                        CrystalMine => Some(("crystalPerHour", rates.crystal, 1)),
                        DeuteriumSynthesizer => Some(("deuteriumPerHour", rates.deuterium, 2)),
                        _ => None,
                    };
                    if let Some((key, rate, index)) = mine {
                        effects.insert(key, rate);
                        effects.insert("energyDemand", snapshot.mine_demand()[index]);
                    } else {
                        effects.insert("energySupply", output.energy_supply);
                        if building == FusionReactor {
                            effects.insert("fusionFuelPerHour", output.fusion_fuel_per_hour);
                        }
                    }
                }
                MetalStorage | CrystalStorage | DeuteriumTank => {
                    effects.insert("storage", game_economy::storage_capacity(level) as f64);
                }
                RoboticsFactory | Shipyard | ResearchLab => {
                    effects.insert("speedMultiplier", 1.0 + n);
                }
                NaniteFactory => {
                    effects.insert("speedMultiplier", 2.0_f64.powi(level));
                }
                Terraformer => {
                    effects.insert(
                        "fields",
                        f64::from(total_fields(orders.planet.fields_base, level)),
                    );
                }
                MissileSilo => {
                    effects.insert("slots", n * super::SILO_SLOTS_PER_LEVEL as f64);
                }
                AllianceDepot => {
                    effects.insert("depotPerHour", n * planet?.depot_per_hour as f64);
                }
                SpaceDock => {
                    effects.insert(
                        "recoveryPercent",
                        super::dock_recovery(level, 1000) as f64 / 10.0,
                    );
                }
                LunarBase => {
                    effects.insert("fields", f64::from(moon_fields(level, 0, moon?).total));
                }
                SensorPhalanx => {
                    effects.insert("range", f64::from(phalanx_reach(level).unwrap_or_default()));
                }
                JumpGate => {
                    effects.insert(
                        "cooldownSeconds",
                        if level == 0 {
                            0.0
                        } else {
                            moon?.jump_gate_cooldown_seconds as f64
                        },
                    );
                }
            }
            Some(BuildingLevel {
                level,
                cost,
                seconds,
                effects,
            })
        })
        .collect()
}
