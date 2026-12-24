//! The first day of an empty planet, played through with the rules of the game.
//!
//! The guide shows [`FIRST_DAY`] with the times that come out here, so it
//! cannot promise what the rules do not allow.

use std::collections::BTreeMap;

use game_economy::{
    building_construction_time, crystal_mine_energy_consumption, crystal_production,
    deuterium_production, deuterium_synthesizer_energy_consumption, metal_mine_energy_consumption,
    metal_production, research_time, shipyard_construction_time, solar_plant_energy,
    storage_capacity, Building, Cost, Requirement, Technology, Unit,
};

use crate::facts;

/// The middle of the places where a home planet can lie.
pub const TEMPERATURE: i32 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The next level.
    Build(Building),
    Research(Technology),
    Units(Unit, i64),
}

use Building::{
    CrystalMine, DeuteriumSynthesizer, MetalMine, ResearchLab, RoboticsFactory, Shipyard,
    SolarPlant,
};
use Step::{Build, Research, Units};

/// In this order, each as soon as it can be paid and its place is free.
pub const FIRST_DAY: &[Step] = &[
    Build(SolarPlant),
    Build(MetalMine),
    Build(MetalMine),
    Build(SolarPlant),
    Build(MetalMine),
    Build(MetalMine),
    Build(SolarPlant),
    Build(CrystalMine),
    Build(SolarPlant),
    Build(CrystalMine),
    Build(DeuteriumSynthesizer),
    Build(CrystalMine),
    Build(SolarPlant),
    Build(DeuteriumSynthesizer),
    Build(DeuteriumSynthesizer),
    Build(SolarPlant),
    Build(CrystalMine),
    Build(CrystalMine),
    Build(ResearchLab),
    Research(Technology::EnergyTechnology),
    Build(MetalMine),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Done {
    pub step: Step,
    /// The level it leads to, or the number of units.
    pub level: i64,
    /// Seconds since the beginning.
    pub starts: i64,
    pub ends: i64,
}

#[derive(Default)]
struct Planet {
    buildings: BTreeMap<Building, i32>,
    technologies: BTreeMap<Technology, i32>,
    stock: [f64; 3],
}

impl Planet {
    fn building(&self, building: Building) -> i32 {
        self.buildings.get(&building).copied().unwrap_or(0)
    }

    fn technology(&self, technology: Technology) -> i32 {
        self.technologies.get(&technology).copied().unwrap_or(0)
    }

    fn meets(&self, requirements: &[Requirement]) -> bool {
        game_economy::missing_requirements(
            requirements,
            |building| self.building(building),
            |technology| self.technology(technology),
        )
        .is_empty()
    }

    fn hourly(&self) -> [f64; 3] {
        let level = |building| self.building(building);
        let (metal, crystal, deuterium) = (
            level(MetalMine),
            level(CrystalMine),
            level(DeuteriumSynthesizer),
        );
        let demand = metal_mine_energy_consumption(metal)
            + crystal_mine_energy_consumption(crystal)
            + deuterium_synthesizer_energy_consumption(deuterium);
        let supply = solar_plant_energy(level(SolarPlant));
        let share = if demand > supply {
            supply / demand
        } else {
            1.0
        };
        [
            facts::value("base_metal") + metal_production(metal, 1) * share,
            facts::value("base_crystal") + crystal_production(crystal, 1) * share,
            deuterium_production(deuterium, TEMPERATURE, 1) * share,
        ]
    }

    fn earn(&mut self, seconds: i64) {
        let (room, earned) = (storage_capacity(0) as f64, self.hourly());
        for (stock, hourly) in self.stock.iter_mut().zip(earned) {
            if *stock < room {
                *stock = (*stock + hourly * seconds as f64 / 3_600.0).min(room);
            }
        }
    }

    /// Seconds until this can be paid, with the mines as they are.
    fn seconds_until_paid(&self, cost: Cost) -> i64 {
        let parts = [cost.metal, cost.crystal, cost.deuterium].map(|amount| amount as f64);
        let hourly = self.hourly();
        (0..3)
            .filter(|at| parts[*at] > self.stock[*at])
            .map(|at| ((parts[at] - self.stock[at]) / hourly[at] * 3_600.0).ceil() as i64)
            .max()
            .unwrap_or(0)
    }

    fn pay(&mut self, cost: Cost) -> bool {
        let parts = [cost.metal, cost.crystal, cost.deuterium].map(|amount| amount as f64);
        let enough = self
            .stock
            .iter()
            .zip(parts)
            .all(|(have, need)| *have >= need);
        if enough {
            for (have, need) in self.stock.iter_mut().zip(parts) {
                *have -= need;
            }
        }
        enough
    }
}

const LONGEST: i64 = 2 * 86_400;

/// Plays the steps, for at most two days. `None` if one does not begin in time.
pub fn play(steps: &[Step]) -> Option<Vec<Done>> {
    let mut planet = Planet {
        stock: ["start_metal", "start_crystal", "start_deuterium"].map(facts::value),
        ..Planet::default()
    };
    let mut done: Vec<Done> = Vec::new();
    // When the place for buildings, research and units is free again.
    let mut busy_until = [0_i64; 3];
    let mut under_way: Vec<Done> = Vec::new();
    let mut next = 0;
    let mut now = 0;
    while now < LONGEST {
        // When something can change again.
        let mut paid_after = 0;
        under_way.retain(|order| {
            if order.ends > now {
                return true;
            }
            match order.step {
                Build(building) => {
                    planet.buildings.insert(building, order.level as i32);
                }
                Research(technology) => {
                    planet.technologies.insert(technology, order.level as i32);
                }
                Units(..) => {}
            }
            false
        });
        while next < steps.len() {
            let step = steps[next];
            let (place, level, cost, requirements) = match step {
                Build(building) => {
                    let level = planet.building(building) + 1;
                    (
                        0,
                        level.into(),
                        building.cost(level),
                        building.requirements(),
                    )
                }
                Research(technology) => {
                    let level = planet.technology(technology) + 1;
                    (
                        1,
                        level.into(),
                        technology.cost(level),
                        technology.requirements(),
                    )
                }
                Units(unit, count) => {
                    let spec = unit.spec();
                    (2, count, spec.cost.times(count), spec.requirements)
                }
            };
            let cost = cost.expect("levels of the first day are in the tables");
            // A laboratory or shipyard that is being upgraded takes no orders.
            let needed = [None, Some(ResearchLab), Some(Shipyard)][place];
            let closed = under_way
                .iter()
                .any(|order| matches!(order.step, Build(building) if Some(building) == needed));
            if busy_until[place] > now || closed || !planet.meets(requirements) || !planet.pay(cost)
            {
                paid_after = planet.seconds_until_paid(cost);
                break;
            }
            let (metal, crystal) = (cost.metal as f64, cost.crystal as f64);
            let level_of = |building| planet.building(building);
            let seconds = match step {
                Build(_) => {
                    building_construction_time(metal, crystal, level_of(RoboticsFactory), 0, 1)
                }
                Research(_) => research_time(metal, crystal, level_of(ResearchLab), 1),
                // One after another.
                Units(_, count) => {
                    let each = count as f64;
                    let one = shipyard_construction_time(
                        metal / each,
                        crystal / each,
                        level_of(Shipyard),
                        0,
                        1,
                    );
                    one * each
                }
            };
            let order = Done {
                step,
                level,
                starts: now,
                ends: now + seconds as i64,
            };
            busy_until[place] = order.ends;
            under_way.push(order);
            done.push(order);
            next += 1;
        }
        if next == steps.len() {
            return Some(done);
        }
        let seconds = under_way
            .iter()
            .map(|order| order.ends - now)
            .chain((paid_after > 0).then_some(paid_after))
            .min()?
            .min(LONGEST);
        planet.earn(seconds);
        now += seconds;
    }
    None
}
