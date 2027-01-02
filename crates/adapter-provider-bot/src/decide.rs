//! From what a bot knows to one order.

use std::collections::BTreeMap;

use game_economy::{Building, Requirement, Technology, Unit, UnitClass};
use serde_json::{json, Value};

use crate::pricing::Quote;
use crate::world::{
    amounts, dice, worth, Amounts, Capabilities, Personality, Place, Planet, Profile, Report,
    Target, World, WORTH,
};

// Orders are planned only from the bot's own observations. Even a complete
// scan becomes unreliable as fleets return or defences finish.
const REPORT_USABLE_SECONDS: i64 = 30 * 60;
const RESCAN_SECONDS: i64 = 5 * 60;
/// A bot waits this long for the best order before it takes a lesser one.
const PATIENCE_HOURS: f64 = 3.0;
const SMALLEST_TRADE: i64 = 2_000;
const OPEN_LISTINGS: i64 = 2;
/// A fleet that carries home less than this is not worth its fuel.
const SMALLEST_LOOT: i64 = 3_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Rest,
    Build {
        planet_id: i32,
        building: Building,
    },
    Research {
        planet_id: i32,
        technology: Technology,
    },
    Produce {
        planet_id: i32,
        unit: Unit,
        quantity: i64,
    },
    Launch {
        planet_id: i32,
        mission: &'static str,
        target_kind: &'static str,
        target: Place,
        ships: BTreeMap<Unit, i64>,
        cargo: Amounts,
        hold_seconds: i64,
        /// Worth of what the flight should bring. 0 if it does not have to pay.
        expected: i64,
    },
    Offer {
        planet_id: i32,
        gives: usize,
        gives_amount: i64,
        wants: usize,
        wants_amount: i64,
        ships: BTreeMap<Unit, i64>,
    },
    Reprice {
        listing_id: i64,
        old_amount: i64,
        wanted_amount: i64,
    },
    Accept {
        planet_id: i32,
        listing_id: i64,
        ships: BTreeMap<Unit, i64>,
    },
}

impl Action {
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Rest => "rest",
            Self::Build { .. } => "build",
            Self::Research { .. } => "research",
            Self::Produce { .. } => "produce",
            Self::Launch { .. } => "launch",
            Self::Offer { .. } => "offer",
            Self::Reprice { .. } => "reprice",
            Self::Accept { .. } => "accept",
        }
    }

    /// Names what is tried, so that a refused order is not tried again at once.
    pub fn key(&self) -> String {
        match self {
            Self::Rest => String::new(),
            Self::Build {
                planet_id,
                building,
            } => format!("build:{planet_id}:{}", building.key()),
            Self::Research { technology, .. } => format!("research:{}", technology.key()),
            Self::Produce {
                planet_id, unit, ..
            } => format!("produce:{planet_id}:{unit}"),
            Self::Launch {
                mission, target, ..
            } => launch_key(mission, *target),
            Self::Offer {
                planet_id,
                gives,
                wants,
                ..
            } => format!("offer:{planet_id}:{gives}:{wants}"),
            Self::Reprice { listing_id, .. } => format!("reprice:{listing_id}"),
            Self::Accept { listing_id, .. } => format!("accept:{listing_id}"),
        }
    }

    /// For the record of the turn, which staff can read.
    pub fn facts(&self) -> Value {
        let units = |ships: &BTreeMap<Unit, i64>| {
            ships
                .iter()
                .map(|(unit, count)| (unit.key().to_string(), json!(count)))
                .collect::<serde_json::Map<_, _>>()
        };
        match self {
            Self::Rest => json!({}),
            Self::Build {
                planet_id,
                building,
            } => json!({"planetId": planet_id, "building": building.key()}),
            Self::Research {
                planet_id,
                technology,
            } => json!({"planetId": planet_id, "research": technology.key()}),
            Self::Produce {
                planet_id,
                unit,
                quantity,
            } => json!({"planetId": planet_id, "unit": unit.key(), "quantity": quantity}),
            Self::Launch {
                planet_id,
                mission,
                target,
                ships,
                cargo,
                ..
            } => json!({
                "planetId": planet_id, "mission": mission, "ships": units(ships), "cargo": cargo,
                "target": [target.galaxy, target.system, target.position],
            }),
            Self::Offer {
                planet_id,
                gives,
                gives_amount,
                wants,
                wants_amount,
                ..
            } => json!({
                "planetId": planet_id, "gives": gives, "givesAmount": gives_amount,
                "wants": wants, "wantsAmount": wants_amount,
            }),
            Self::Reprice {
                listing_id,
                old_amount,
                wanted_amount,
            } => json!({
                "listingId": listing_id, "oldAmount": old_amount, "wantedAmount": wanted_amount,
            }),
            Self::Accept {
                planet_id,
                listing_id,
                ..
            } => json!({"planetId": planet_id, "listingId": listing_id}),
        }
    }
}

fn launch_key(mission: &str, target: Place) -> String {
    format!(
        "launch:{mission}:{}:{}:{}",
        target.galaxy, target.system, target.position
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub action: Action,
    /// A short code, for staff.
    pub why: &'static str,
}

fn because(why: &'static str, action: Action) -> Decision {
    Decision { action, why }
}

/// The one order of this turn. The same arguments always give the same order.
pub fn decide(world: &World, profile: &Profile, turn: i64) -> Decision {
    decide_with_capabilities(world, profile, turn, &Capabilities::default())
}

pub fn decide_with_capabilities(
    world: &World,
    profile: &Profile,
    turn: i64,
    caps: &Capabilities,
) -> Decision {
    let mind = Mind {
        caps,
        world,
        profile,
        turn,
    };
    if let Some(decision) = mind.save_from_attack() {
        return decision;
    }
    // Weak players do not see every chance.
    if mind.dice(10) % 100 < u32::from(10 - profile.difficulty.clamp(1, 10)) * 4 {
        return because("hesitates", Action::Rest);
    }
    // A scouting report may expire before the next turn. Evaluate it while
    // fresh, keeping the same home defence and flight slot safeguards.
    if let Some(raid) = mind.best_launch(Mind::raid) {
        return raid;
    }
    // Fleets first on some turns only: a planet that never grows raids nobody.
    let fleets_first = mind.dice(11) % 100 < mind.fleet_share();
    let fleet = || mind.fly();
    if fleets_first {
        if let Some(decision) = fleet() {
            return decision;
        }
    }
    mind.trade()
        .or_else(|| mind.develop())
        .or_else(|| if fleets_first { None } else { fleet() })
        .unwrap_or_else(|| because("nothing_affordable", Action::Rest))
}

/// Let the worker skip order-book and route queries on non-trading turns.
pub fn checks_market(profile: &Profile, turn: i64) -> bool {
    let chance = match profile.personality {
        Personality::Trader => 75 + u32::from(profile.difficulty.min(10)) * 2,
        Personality::Balanced | Personality::Miner => 24,
        _ => 15,
    };
    dice(profile.seed, turn, 13) % 100 < chance
}

struct Mind<'a> {
    caps: &'a Capabilities,
    world: &'a World,
    profile: &'a Profile,
    turn: i64,
}

/// Something the bot would like to have next.
struct Wish {
    action: Action,
    why: &'static str,
    cost: Amounts,
    energy: i64,
    score: f64,
}

#[derive(Clone, Copy)]
enum Goal {
    Building(Building, i32),
    Technology(Technology, i32),
}

fn sends_expeditions(personality: Personality) -> bool {
    matches!(
        personality,
        Personality::Explorer | Personality::Balanced | Personality::Trader
    )
}

impl Mind<'_> {
    fn dice(&self, use_: u64) -> u32 {
        dice(self.profile.seed, self.turn, use_)
    }

    fn allowed(&self, action: &Action) -> bool {
        !self.world.avoid.contains(&action.key())
    }

    /// Percent of the turns on which fleets come before the economy.
    fn fleet_share(&self) -> u32 {
        match self.profile.personality {
            Personality::Aggressive => 60,
            Personality::Explorer => 50,
            Personality::Balanced => 35,
            Personality::Trader => 20,
            Personality::Defensive | Personality::Miner => 15,
        }
    }

    // --- Under attack -----------------------------------------------------

    /// Respond only to the destination and ETA shown in the incoming list.
    /// No knowledge of the attacker's strength, technology or cargo is needed.
    fn save_from_attack(&self) -> Option<Decision> {
        if !self.caps.defend {
            return None;
        }
        let mut threats: Vec<_> = self
            .world
            .planets
            .iter()
            .enumerate()
            .filter_map(|(index, planet)| Some((planet.attack_in?, index, planet)))
            .collect();
        threats.sort_by_key(|(eta, _, planet)| (*eta, planet.id));
        for (eta, index, planet) in threats {
            if let Some(action) = self.evacuate(planet, eta) {
                return Some(because("saves_from_attack", action));
            }
            // If flight is impossible, spend exposed resources here, even
            // when a safer colony has the better long-term investment.
            let mut wishes = Vec::new();
            self.wishes_for(planet, index == 0, &mut wishes);
            let best = wishes
                .into_iter()
                .filter(|wish| {
                    self.allowed(&wish.action)
                        && affordable(&planet.stock, &wish.cost)
                        && wish.energy <= planet.energy.max(0)
                        && match wish.action {
                            Action::Produce { unit, .. } => {
                                unit.class() == UnitClass::Defence
                                    && !planet.producing.contains_key(&unit)
                            }
                            Action::Build { .. } | Action::Research { .. } => true,
                            _ => false,
                        }
                })
                .max_by_key(|wish| (wish.why == "defends", worth(&wish.cost)));
            if let Some(wish) = best {
                return Some(because(wish.why, wish.action));
            }
        }
        None
    }

    fn evacuate(&self, planet: &Planet, eta: i64) -> Option<Action> {
        if self.world.free_fleet_slots < 1 || planet.stock[2] <= 0 {
            return None;
        }
        let ships = mobile(&planet.units);
        if ships.is_empty() {
            return None;
        }
        let available = |mission, place| {
            !self.world.avoid.contains(&launch_key(mission, place))
                && !self.is_flying(mission, place)
        };
        let refuge = self
            .world
            .planets
            .iter()
            .filter(|other| {
                other.id != planet.id
                    && other.attack_in.is_none()
                    && available("deploy", other.place)
            })
            .min_by_key(|other| (distance_key(planet.place, other.place), other.id));
        // A single planet has no deployment route. Prefer a real salvage
        // trip over expedition risk. The launch preview checks the return
        // against impact and retries another route if it would be too early.
        let salvage = || {
            if !self.caps.recycle
                || !(ships.contains_key(&Unit::Recycler) || ships.contains_key(&Unit::Salvager))
            {
                return None;
            }
            self.world
                .debris
                .iter()
                .filter(|(at, amount)| *amount > 0 && available("harvest", *at))
                .min_by_key(|(at, _)| (distance_key(planet.place, *at), *at))
                .map(|(at, _)| *at)
        };
        let (mission, target_kind, target, hold_seconds) = if let Some(other) = refuge {
            ("deploy", "planet", other.place, 0)
        } else if let Some(at) = salvage() {
            ("harvest", "debris", at, 0)
        } else {
            let at = Place {
                position: self.world.expedition_position,
                ..planet.place
            };
            if !self.caps.expedition
                || self.world.free_expedition_slots < 1
                || self.world.expedition_hold_seconds <= eta
                || !available("expedition", at)
            {
                return None;
            }
            (
                "expedition",
                "expedition_slot",
                at,
                self.world.expedition_hold_seconds,
            )
        };
        let reserve = fuel_reserve(&ships);
        let mut room = capacity(&ships) - reserve;
        let mut cargo = [0; 3];
        for kind in [2, 1, 0] {
            let free = planet.stock[kind] - if kind == 2 { reserve } else { 0 };
            cargo[kind] = free.min(room).max(0);
            room -= cargo[kind];
        }
        Some(Action::Launch {
            planet_id: planet.id,
            mission,
            target_kind,
            target,
            ships,
            cargo,
            hold_seconds,
            expected: 0,
        })
    }

    // --- Economy ----------------------------------------------------------

    fn develop(&self) -> Option<Decision> {
        let threatened = self.caps.defend
            && self
                .world
                .planets
                .iter()
                .any(|planet| planet.attack_in.is_some());
        let mut wishes = Vec::new();
        for (index, planet) in self.world.planets.iter().enumerate() {
            self.wishes_for(planet, index == 0, &mut wishes);
        }
        wishes.retain(|wish| wish.score.is_finite() && self.allowed(&wish.action));
        // Weak players misjudge what is best.
        let doubt = f64::from(10 - self.profile.difficulty.clamp(1, 10)) * 0.06;
        for (index, wish) in wishes.iter_mut().enumerate() {
            let noise = f64::from(self.dice(100 + index as u64) % 1_000) / 1_000.0;
            wish.score *= 1.0 + doubt * (noise * 2.0 - 1.0);
        }
        // The key decides between equal scores.
        wishes.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.action.key().cmp(&b.action.key()))
        });
        let mut saving_for: BTreeMap<i32, i64> = BTreeMap::new();
        for wish in &wishes {
            let planet = self.planet_of(&wish.action)?;
            let price = worth(&wish.cost);
            if wish.energy > planet.energy.max(0) {
                continue;
            }
            // What is saved for a better wish is not spent on a large lesser one.
            if saving_for
                .get(&planet.id)
                .is_some_and(|goal| price * 5 > *goal)
            {
                continue;
            }
            if affordable(&planet.stock, &wish.cost) {
                return Some(because(wish.why, wish.action.clone()));
            }
            // A stranded colony may have no local source of the missing
            // material. Supply one real project, never a speculative dump.
            if !threatened
                && matches!(wish.action, Action::Build { .. } | Action::Research { .. })
                && hours_until(planet, &wish.cost) > PATIENCE_HOURS
            {
                if let Some(supply) = self.resupply(planet, &wish.cost) {
                    return Some(supply);
                }
            }
            let full = (0..3).any(|kind| planet.stock[kind] >= planet.capacity[kind]);
            if !threatened && !full && hours_until(planet, &wish.cost) <= PATIENCE_HOURS {
                saving_for.entry(planet.id).or_insert(price);
            }
        }
        None
    }

    fn planet_of(&self, action: &Action) -> Option<&Planet> {
        let id = match action {
            Action::Build { planet_id, .. }
            | Action::Research { planet_id, .. }
            | Action::Produce { planet_id, .. } => *planet_id,
            _ => return None,
        };
        self.world.planets.iter().find(|planet| planet.id == id)
    }

    fn wishes_for(&self, planet: &Planet, home: bool, wishes: &mut Vec<Wish>) {
        // Worth of an hour of this planet, the measure for everything else.
        let income = worth(&planet.per_hour).max(100) as f64;
        // The benefit of one step is counted in hours of income.
        let score = |benefit_hours: f64, cost: &Amounts| {
            benefit_hours * income / (worth(cost) as f64 + income * 0.5)
        };
        let build = |building: Building, benefit_hours: f64, why: &'static str| {
            let offer = planet.buildings.iter().find(|one| one.item == building)?;
            if !planet.building.is_empty()
                || (building == Building::Shipyard && !planet.producing.is_empty())
                || (building == Building::ResearchLab && self.world.researching)
            {
                return None;
            }
            let cost = amounts(&offer.cost);
            Some(Wish {
                action: Action::Build {
                    planet_id: planet.id,
                    building,
                },
                why,
                cost,
                energy: offer.cost.energy,
                score: score(benefit_hours, &cost),
            })
        };

        let short_of_energy = planet.energy < 0;
        if planet.energy < 20 + planet.level(Building::MetalMine) as i64 {
            let weight = if short_of_energy { 60.0 } else { 14.0 };
            wishes.extend(build(Building::SolarPlant, weight, "needs_energy"));
            if planet.level(Building::SolarPlant) >= 16 {
                wishes.extend(build(Building::FusionReactor, weight, "needs_energy"));
            }
        }
        for (kind, storage) in [
            Building::MetalStorage,
            Building::CrystalStorage,
            Building::DeuteriumTank,
        ]
        .into_iter()
        .enumerate()
        {
            let filled = planet.stock[kind] as f64 / planet.capacity[kind].max(1) as f64;
            let soon = planet.stock[kind] + planet.per_hour[kind] * 8 >= planet.capacity[kind];
            if filled >= 0.75 || soon {
                wishes.extend(build(storage, 10.0 * (0.5 + filled), "needs_storage"));
            }
        }
        if !short_of_energy {
            let zeal = match self.profile.personality {
                Personality::Miner => 1.6,
                Personality::Trader => 1.25,
                Personality::Aggressive => 0.85,
                _ => 1.0,
            };
            for (mine, gain) in mine_gains(planet) {
                // What the mine brings in 60 hours, in hours of income.
                wishes.extend(build(mine, zeal * gain * 60.0 / income, "grows_mines"));
            }
        }
        for (goal, weight) in self.goals(planet, home) {
            match self.next_step(planet, goal, 0) {
                Some(Goal::Building(building, _)) => {
                    wishes.extend(build(building, weight, "prepares"));
                }
                Some(Goal::Technology(technology, _)) => {
                    if let Some(wish) = self.research(planet, technology, weight, &score) {
                        wishes.push(wish);
                    }
                }
                None => {}
            }
        }
        self.units(planet, home, income, wishes);
    }

    fn research(
        &self,
        planet: &Planet,
        technology: Technology,
        weight: f64,
        score: &dyn Fn(f64, &Amounts) -> f64,
    ) -> Option<Wish> {
        if self.world.researching || planet.building.contains(&Building::ResearchLab) {
            return None;
        }
        // Research runs on one planet; the others do not wait for it.
        let offer = planet.research.iter().find(|one| one.item == technology)?;
        let cost = amounts(&offer.cost);
        Some(Wish {
            action: Action::Research {
                planet_id: planet.id,
                technology,
            },
            why: "researches",
            cost,
            energy: offer.cost.energy,
            score: score(weight, &cost),
        })
    }

    /// What this personality wants to reach, with how much it wants it. The
    /// levels grow with the mines.
    fn goals(&self, planet: &Planet, home: bool) -> Vec<(Goal, f64)> {
        use Building as B;
        use Technology as T;
        let mines = (planet.level(B::MetalMine) + planet.level(B::CrystalMine)) / 2;
        let tier = |divisor: i32, most: i32| (mines / divisor).min(most);
        let mut goals = vec![
            (Goal::Building(B::RoboticsFactory, tier(3, 10)), 6.0),
            (Goal::Building(B::Shipyard, tier(4, 8)), 4.0),
        ];
        if mines >= 20 {
            goals.push((Goal::Building(B::NaniteFactory, tier(10, 4)), 8.0));
        }
        // Fields: the terraformer before the last ones are gone.
        if planet.buildings.len() == 1 && planet.buildings[0].item == B::Terraformer {
            goals.push((
                Goal::Building(B::Terraformer, planet.level(B::Terraformer) + 1),
                20.0,
            ));
        }
        if !home {
            return goals;
        }
        goals.extend([
            (Goal::Building(B::ResearchLab, tier(3, 10)), 5.0),
            (Goal::Technology(T::EnergyTechnology, tier(3, 12)), 3.0),
            (Goal::Technology(T::ComputerTechnology, tier(3, 10)), 4.0),
            (Goal::Technology(T::EspionageTechnology, tier(3, 8)), 3.0),
            (Goal::Technology(T::CombustionDrive, tier(3, 8)), 3.5),
            (Goal::Technology(T::ImpulseDrive, tier(4, 8)), 3.0),
        ]);
        // Ordinary development stops at shipyard 8. Mature home worlds
        // pursue the actual unit requirements, including any research
        // prerequisites resolved by next_step, only for their own roles.
        let personality = self.profile.personality;
        for (unit, pursue) in [
            (Unit::Excavator, mines >= 12),
            (
                Unit::Surveyor,
                mines >= 18 && self.caps.expedition && sends_expeditions(personality),
            ),
            (
                Unit::Salvager,
                mines >= 24 && personality.raids() && (self.caps.recycle || self.caps.attack),
            ),
        ] {
            if pursue {
                for requirement in unit.spec().requirements {
                    let goal = match *requirement {
                        Requirement::Building(item, level) => Goal::Building(item, level),
                        Requirement::Technology(item, level) => Goal::Technology(item, level),
                    };
                    goals.push((goal, 4.0));
                }
            }
        }
        let mut like = |list: &[(Goal, f64)]| goals.extend_from_slice(list);
        match self.profile.personality {
            Personality::Aggressive => like(&[
                (Goal::Technology(T::WeaponsTechnology, tier(3, 14)), 5.0),
                (Goal::Technology(T::ShieldingTechnology, tier(3, 14)), 4.0),
                (Goal::Technology(T::ArmourTechnology, tier(3, 14)), 5.0),
                (Goal::Technology(T::LaserTechnology, tier(3, 10)), 4.0),
                (Goal::Technology(T::IonTechnology, tier(6, 5)), 4.0),
                (Goal::Technology(T::HyperspaceDrive, tier(6, 6)), 4.0),
            ]),
            Personality::Defensive => like(&[
                (Goal::Technology(T::ShieldingTechnology, tier(3, 14)), 5.0),
                (Goal::Technology(T::ArmourTechnology, tier(3, 14)), 4.0),
                (Goal::Technology(T::LaserTechnology, tier(3, 10)), 5.0),
                (Goal::Technology(T::WeaponsTechnology, tier(4, 12)), 4.0),
                (Goal::Technology(T::IonTechnology, tier(5, 6)), 3.0),
                (Goal::Technology(T::PlasmaTechnology, tier(7, 7)), 4.0),
            ]),
            Personality::Explorer => like(&[
                (Goal::Technology(T::Astrophysics, tier(3, 12)), 8.0),
                (Goal::Technology(T::HyperspaceDrive, tier(7, 5)), 3.0),
            ]),
            Personality::Trader => like(&[
                (Goal::Technology(T::Astrophysics, tier(5, 8)), 4.0),
                (Goal::Technology(T::ShieldingTechnology, tier(6, 6)), 2.0),
            ]),
            Personality::Miner => like(&[
                (Goal::Technology(T::Astrophysics, tier(4, 10)), 5.0),
                (Goal::Technology(T::PlasmaTechnology, tier(7, 7)), 3.0),
            ]),
            Personality::Balanced => like(&[
                (Goal::Technology(T::Astrophysics, tier(4, 9)), 5.0),
                (Goal::Technology(T::WeaponsTechnology, tier(4, 10)), 3.0),
                (Goal::Technology(T::ShieldingTechnology, tier(4, 10)), 3.0),
                (Goal::Technology(T::ArmourTechnology, tier(4, 10)), 3.0),
                (Goal::Technology(T::LaserTechnology, tier(4, 8)), 3.0),
            ]),
        }
        goals
    }

    /// The goal itself, or what has to be built or researched first.
    fn next_step(&self, planet: &Planet, goal: Goal, depth: u8) -> Option<Goal> {
        let (reached, requirements) = match goal {
            Goal::Building(building, level) => {
                (planet.level(building) >= level, building.requirements())
            }
            Goal::Technology(technology, level) => (
                self.world.technology(technology) >= level,
                technology.requirements(),
            ),
        };
        if reached || depth > 12 {
            return None;
        }
        let missing = requirements.iter().find_map(|requirement| {
            let step = match *requirement {
                Requirement::Building(building, level) => Goal::Building(building, level),
                Requirement::Technology(technology, level) => Goal::Technology(technology, level),
            };
            self.next_step(planet, step, depth + 1)
        });
        Some(missing.unwrap_or(goal))
    }

    // --- Ships and defences -------------------------------------------------

    fn units(&self, planet: &Planet, home: bool, income: f64, wishes: &mut Vec<Wish>) {
        if planet.building.contains(&Building::Shipyard) || planet.producing.len() >= 3 {
            return;
        }
        let threatened = self.caps.defend && planet.attack_in.is_some();
        let full = (0..3).any(|kind| planet.stock[kind] * 10 >= planet.capacity[kind] * 9);
        // Part of the stock that one order may take.
        let share = match (threatened, full) {
            (true, _) => 1.0,
            (_, true) => 0.6,
            _ => 0.3,
        };
        let held = |unit: Unit| {
            let flying: i64 = if home {
                self.world
                    .fleets
                    .iter()
                    .filter_map(|fleet| fleet.ships.get(&unit))
                    .sum()
            } else {
                0
            };
            planet.count(unit) + planet.producing.get(&unit).copied().unwrap_or(0) + flying
        };
        let mut order = |unit: Unit, wanted: i64, weight: f64, why: &'static str| {
            let Some(offer) = planet.shipyard.iter().find(|one| one.item == unit) else {
                return;
            };
            let one = amounts(&offer.cost);
            let payable = (0..3)
                .filter(|kind| one[*kind] > 0)
                .map(|kind| (planet.stock[kind] as f64 * share) as i64 / one[kind])
                .min()
                .unwrap_or(0);
            let quantity = wanted
                .min(payable.max(1))
                .min(self.world.max_units_per_order.max(1));
            if quantity < 1 {
                return;
            }
            let cost = one.map(|amount| amount.saturating_mul(quantity));
            // Units bring no income, so their score does not fall with the
            // number ordered.
            wishes.push(Wish {
                action: Action::Produce {
                    planet_id: planet.id,
                    unit,
                    quantity,
                },
                why,
                cost,
                energy: offer.cost.energy,
                score: weight * income / (worth(&one) as f64 + income * 0.5),
            });
        };

        let personality = self.profile.personality;
        let mines = i64::from(planet.level(Building::MetalMine));
        if home {
            let cargo = match personality {
                Personality::Trader => mines,
                Personality::Aggressive | Personality::Explorer => mines / 2,
                _ => mines / 4,
            };
            order(
                Unit::SmallCargo,
                cargo - held(Unit::SmallCargo) - 5 * held(Unit::LargeCargo),
                3.0,
                "needs_cargo_ships",
            );
            if self.caps.spy && personality.raids() {
                order(
                    Unit::EspionageProbe,
                    mines / 3 - held(Unit::EspionageProbe),
                    3.0,
                    "needs_probes",
                );
            }
            if self.caps.recycle && (personality.raids() || personality == Personality::Explorer) {
                order(
                    Unit::Recycler,
                    mines / 8 - held(Unit::Recycler),
                    4.0,
                    "needs_recyclers",
                );
            }
            // The expedition bonus applies once per fleet. Count ships on
            // missions as well as those already waiting in the yard.
            if self.caps.expedition
                && sends_expeditions(personality)
                && self.world.free_expedition_slots > 0
            {
                let exploring = self
                    .world
                    .fleets
                    .iter()
                    .filter(|fleet| fleet.mission == "expedition")
                    .count() as i64;
                let wanted = self.world.free_expedition_slots + exploring - held(Unit::Surveyor);
                order(Unit::Surveyor, wanted, 5.0, "prepares");
            }
            if (self.caps.attack || self.caps.recycle) && personality.raids() {
                order(Unit::Salvager, 1 - held(Unit::Salvager), 5.0, "arms");
            }
            if self.caps.colonize && self.world.free_colony_slots > 0 {
                order(
                    Unit::ColonyShip,
                    1 - held(Unit::ColonyShip),
                    30.0,
                    "wants_a_colony",
                );
            }
        }
        if planet.energy < 0 && planet.max_temperature > 0 {
            order(Unit::SolarSatellite, 5, 10.0, "needs_energy");
        }

        if !threatened && planet.energy >= game_economy::EXCAVATOR_ENERGY {
            let sites = game_economy::active_excavators(
                game_economy::MAX_ACTIVE_EXCAVATORS,
                planet.level(Building::MetalMine),
                planet.level(Building::CrystalMine),
                planet.level(Building::DeuteriumSynthesizer),
            );
            // Net power already includes installed crawlers. Reserve the full
            // draw of pending units before committing any remaining surplus.
            let pending = planet.producing.get(&Unit::Excavator).copied().unwrap_or(0);
            let spare = planet.energy / game_economy::EXCAVATOR_ENERGY - pending;
            let wanted = spare.min(sites - held(Unit::Excavator));
            order(Unit::Excavator, wanted, 2.0, "grows_mines");
        }

        // Hours of income that stand in defences and in war ships.
        let (defence_hours, fleet_hours) = match personality {
            Personality::Aggressive => (10.0, 60.0),
            Personality::Defensive => (60.0, 4.0),
            Personality::Trader => (16.0, 2.0),
            Personality::Explorer => (8.0, 14.0),
            Personality::Miner => (24.0, 0.0),
            Personality::Balanced => (20.0, 20.0),
        };
        let mut arm = |class: UnitClass, hours: f64, why: &'static str| {
            if hours <= 0.0 || (class == UnitClass::Ship && !home) {
                return;
            }
            let of_class = || {
                Unit::ALL.iter().copied().filter(move |unit| {
                    fights_well(*unit)
                        && unit.class() == class
                        && (*unit != Unit::Surveyor || self.caps.expedition)
                })
            };
            let have: i64 = of_class()
                .map(|unit| worth(&amounts(&unit.spec().cost)).saturating_mul(held(unit)))
                .sum();
            let want = hours * income;
            let mut missing = 1.0 - have as f64 / want;
            if (threatened && class == UnitClass::Defence) || full {
                missing = missing.max(0.6);
            }
            if missing <= 0.0 {
                return;
            }
            // The dearest type of which several can be paid; one in three
            // orders is for something cheaper, which makes a mixed force.
            let minimum = if threatened && class == UnitClass::Defence {
                1
            } else {
                3
            };
            let mut types = of_class()
                .filter(|unit| {
                    planet.shipyard.iter().any(|offer| {
                        offer.item == *unit
                            && amounts(&offer.cost).iter().zip(planet.stock).all(
                                |(price, stock)| price * minimum <= (stock as f64 * share) as i64,
                            )
                    }) && unit
                        .spec()
                        .max_per_location
                        .is_none_or(|most| held(*unit) < most)
                })
                .collect::<Vec<_>>();
            types.sort_by_key(|unit| (worth(&amounts(&unit.spec().cost)), *unit));
            let use_ = 20 + class as u64;
            let cheaper = usize::from(types.len() > 1 && self.dice(use_).is_multiple_of(3));
            let Some(unit) = types.iter().rev().nth(cheaper).copied() else {
                return;
            };
            let price = worth(&amounts(&unit.spec().cost)).max(1);
            let most = unit.spec().max_per_location.unwrap_or(i64::MAX);
            let wanted = ((want * missing) as i64 / price).clamp(1, most);
            let weight = if threatened { 20.0 } else { 2.5 };
            order(unit, wanted, weight * missing, why);
        };
        if self.caps.defend {
            arm(UnitClass::Defence, defence_hours, "defends");
        }
        if self.caps.attack {
            arm(UnitClass::Ship, fleet_hours, "arms");
        }
    }

    // --- Fleets -------------------------------------------------------------

    fn launch_sites(&self) -> impl Iterator<Item = &Planet> {
        // Keep one slot for evacuation when another colony can shelter ships.
        let reserve = i64::from(self.caps.defend && self.world.planets.len() > 1);
        self.world.planets.iter().filter(move |planet| {
            self.world.free_fleet_slots > reserve
                && planet.attack_in.is_none()
                && planet.stock[2] > 0
        })
    }

    /// Compare real, independently viable fleets. A colony cannot borrow
    /// another world's ships or fuel. Give a nearby run the edge over a
    /// marginally richer long haul. Exact fuel is checked by the preview.
    fn best_launch(&self, plan: impl Fn(&Self, &Planet) -> Option<Decision>) -> Option<Decision> {
        self.launch_sites()
            .filter_map(|site| {
                let decision = plan(self, site)?;
                let Action::Launch {
                    target, expected, ..
                } = &decision.action
                else {
                    return None;
                };
                if !self.allowed(&decision.action) {
                    return None;
                }
                let distance = distance_key(site.place, *target);
                let travel = if distance.0 > 0 {
                    150
                } else if distance.1 > 0 {
                    115
                } else {
                    100
                };
                let value = i128::from(*expected) * 100 / travel;
                Some(((value, std::cmp::Reverse((distance, site.id))), decision))
            })
            .max_by_key(|(score, _)| *score)
            .map(|(_, decision)| decision)
    }

    fn fly(&self) -> Option<Decision> {
        self.best_launch(Mind::colonise)
            .or_else(|| self.best_launch(Mind::harvest))
            .or_else(|| self.best_launch(Mind::spy))
            .or_else(|| self.best_launch(Mind::explore))
    }

    fn resupply(&self, destination: &Planet, cost: &Amounts) -> Option<Decision> {
        let target = destination.place;
        if !self.caps.trade
            || destination.attack_in.is_some()
            || self.is_flying("transport", target)
            || self.is_flying("deploy", target)
            || !affordable(&destination.capacity, cost)
        {
            return None;
        }
        let cargo = std::array::from_fn(|i| (cost[i] - destination.stock[i]).max(0));
        let load = cargo.into_iter().fold(0_i64, i64::saturating_add);
        if load < SMALLEST_TRADE {
            return None;
        }
        self.best_launch(|_, source| {
            if source.id == destination.id {
                return None;
            }
            let ships = carriers(source, load)?;
            // Retain at least half the donor's reserves and four hours'
            // production of the resources it sends. Leave room for fuel too.
            let mut draw = cargo;
            draw[2] = draw[2].saturating_add(fuel_reserve(&ships));
            if (0..3).any(|i| {
                draw[i] > 0
                    && (draw[i] > source.stock[i] / 2
                        || source.stock[i] - draw[i] < source.per_hour[i].saturating_mul(4))
            }) {
                return None;
            }
            Some(because(
                "supplies_colony",
                Action::Launch {
                    planet_id: source.id,
                    mission: "transport",
                    target_kind: "planet",
                    target,
                    ships,
                    cargo,
                    hold_seconds: 0,
                    expected: worth(&cargo),
                },
            ))
        })
    }

    fn is_flying(&self, mission: &str, target: Place) -> bool {
        self.world
            .fleets
            .iter()
            .any(|fleet| fleet.mission == mission && fleet.target == target)
    }

    fn colonise(&self, home: &Planet) -> Option<Decision> {
        if !self.caps.colonize {
            return None;
        }
        let colonising = |fleet: &crate::Fleet| fleet.mission == "colonize";
        if self.world.free_colony_slots < 1
            || home.count(Unit::ColonyShip) < 1
            || self.world.fleets.iter().any(colonising)
        {
            return None;
        }
        let place = self
            .world
            .empty_places
            .iter()
            .filter(|place| !self.world.avoid.contains(&launch_key("colonize", **place)))
            .min_by_key(|place| (distance_key(home.place, **place), **place))?;
        let mut action = launch(
            home,
            "colonize",
            "empty_coordinate",
            *place,
            [(Unit::ColonyShip, 1)].into(),
        );
        // Take supplies for the first mines and power plant. Keep the
        // origin's deuterium for fuel and most of its industrial stock.
        if let Action::Launch { cargo, ships, .. } = &mut action {
            let room = (capacity(ships) - fuel_reserve(ships)).max(0);
            cargo[0] = (room * 2 / 3).min(home.stock[0].max(0) / 5);
            cargo[1] = (room / 3).min(home.stock[1].max(0) / 5);
        }
        Some(because("founds_a_colony", action))
    }

    fn spy(&self, home: &Planet) -> Option<Decision> {
        if !self.caps.spy {
            return None;
        }
        let probes = home.count(Unit::EspionageProbe);
        if !self.profile.personality.raids() || probes < 1 || power(&warships(&home.units)) <= 0.0 {
            return None;
        }
        // Retry partial intelligence after a short cooldown, without
        // continuously probing the same well-protected player.
        let target = self
            .world
            .targets
            .iter()
            .filter(|target| {
                !self.is_flying("attack", target.place)
                    && !self.is_flying("espionage", target.place)
                    && !self
                        .world
                        .avoid
                        .contains(&launch_key("espionage", target.place))
                    && target.report.as_ref().is_none_or(|report| {
                        !(0..=REPORT_USABLE_SECONDS).contains(&report.age_seconds)
                            || (report.age_seconds >= RESCAN_SECONDS
                                && report_power(report).is_none())
                    })
            })
            .min_by_key(|target| {
                (
                    target.report.is_some(),
                    std::cmp::Reverse(target.report.as_ref().map(|report| report.age_seconds)),
                    distance_key(home.place, target.place),
                    target.place,
                )
            })?;
        // More, if the last ones did not see all.
        let blind = target
            .report
            .as_ref()
            .is_some_and(|report| report_power(report).is_none());
        let usual = 2 + i64::from(self.profile.difficulty) / 2;
        let sent = probes.min(if blind { 3 * usual } else { usual });
        Some(because(
            "spies",
            launch(
                home,
                "espionage",
                "planet",
                target.place,
                [(Unit::EspionageProbe, sent)].into(),
            ),
        ))
    }

    fn raid(&self, home: &Planet) -> Option<Decision> {
        if !self.caps.attack {
            return None;
        }
        if !self.profile.personality.raids() {
            return None;
        }
        let fighters = warships(&home.units);
        let strength = power(&fighters);
        if strength <= 0.0 {
            return None;
        }
        // Careful players want a clearer advantage. A better player judges
        // more exactly and dares more.
        let mut ratio = 2.6 - f64::from(self.profile.difficulty.clamp(1, 10)) * 0.1;
        if self.profile.personality == Personality::Balanced {
            ratio += 0.5;
        }
        let (target, ships, loot, _) = self
            .world
            .targets
            .iter()
            .filter(|target| {
                !self.is_flying("attack", target.place)
                    && !self.is_flying("espionage", target.place)
                    && !self
                        .world
                        .avoid
                        .contains(&launch_key("attack", target.place))
            })
            .filter_map(|target| {
                let report = usable_report(target)?;
                let defenders = report_power(report)?;
                // Older reports warrant a larger margin for returning fleets.
                let age = report.age_seconds as f64 / REPORT_USABLE_SECONDS as f64;
                let minimum = (defenders * (ratio + age)).max(1.0);
                if strength < minimum {
                    return None;
                }
                let prize = report
                    .stock
                    .iter()
                    .fold(0_i64, |sum, amount| sum.saturating_add(amount / 2));
                // Leave surplus escorts at home. If carriers are scarce, the
                // escorts still need room for the part of the prize they carry.
                let cargo =
                    [Unit::LargeCargo, Unit::SmallCargo]
                        .into_iter()
                        .fold(0_i64, |sum, unit| {
                            sum.saturating_add(unit.spec().cargo.saturating_mul(home.count(unit)))
                        });
                let hold = (prize - cargo).max(0);
                let fraction = (minimum / strength)
                    .max(hold as f64 / capacity(&fighters).max(1) as f64)
                    .min(1.0);
                let mut ships: BTreeMap<_, _> = fighters
                    .iter()
                    .map(|(&unit, &count)| {
                        (
                            unit,
                            ((count as f64 * fraction).ceil() as i64).clamp(1, count),
                        )
                    })
                    .collect();
                if power(&ships) < minimum {
                    return None;
                }
                for carrier in [Unit::LargeCargo, Unit::SmallCargo] {
                    let missing = prize - capacity(&ships);
                    let each = carrier.spec().cargo;
                    if missing <= 0 {
                        break;
                    }
                    let sent = (1 + (missing - 1) / each).min(home.count(carrier));
                    if sent > 0 {
                        ships.insert(carrier, sent);
                    }
                }
                let carried = capacity(&ships).min(prize) as f64 / prize.max(1) as f64;
                let loot = (worth(&report.stock) as f64 / 2.0 * carried) as i64;
                // Compare prospective loot against exposure, not against
                // invisible defender levels. Actual fuel is checked at launch.
                let exposure = defenders / power(&ships).max(1.0);
                let value: f64 = ships
                    .iter()
                    .map(|(unit, count)| worth(&amounts(&unit.spec().cost)) as f64 * *count as f64)
                    .sum();
                let risk = value * exposure.powi(2) * 0.08;
                let net = loot as f64 * (1.0 - 0.25 * age) - risk;
                (net >= SMALLEST_LOOT as f64).then_some((target, ships, loot, net as i64))
            })
            .max_by_key(|(target, _, _, net)| {
                (
                    *net,
                    std::cmp::Reverse((distance_key(home.place, target.place), target.place)),
                )
            })?;
        let mut action = launch(home, "attack", "planet", target.place, ships);
        if let Action::Launch { expected, .. } = &mut action {
            *expected = loot;
        }
        Some(because("raids", action))
    }

    fn harvest(&self, home: &Planet) -> Option<Decision> {
        if !self.caps.recycle {
            return None;
        }
        let space = [Unit::Recycler, Unit::Salvager]
            .into_iter()
            .fold(0_i64, |sum, unit| {
                sum.saturating_add(unit.spec().cargo.saturating_mul(home.count(unit)))
            });
        let (place, amount) = self
            .world
            .debris
            .iter()
            .filter(|(place, amount)| {
                *amount > 0
                    && !self.is_flying("harvest", *place)
                    && !self.world.avoid.contains(&launch_key("harvest", *place))
            })
            .max_by_key(|(place, amount)| {
                (
                    (*amount).min(space),
                    std::cmp::Reverse((distance_key(home.place, *place), *place)),
                )
            })?;
        // Use the larger recycler holds first. Commit warships only for
        // debris that would be left behind. The server preview prices fuel.
        let mut remaining = *amount;
        let mut ships = BTreeMap::new();
        for unit in [Unit::Recycler, Unit::Salvager] {
            if remaining <= 0 {
                break;
            }
            let each = unit.spec().cargo;
            let sent = (1 + (remaining - 1) / each).min(home.count(unit));
            if sent > 0 {
                ships.insert(unit, sent);
                remaining = remaining.saturating_sub(sent.saturating_mul(each)).max(0);
            }
        }
        if ships.is_empty() {
            return None;
        }
        let mut action = launch(home, "harvest", "debris", *place, ships);
        if let Action::Launch { expected, .. } = &mut action {
            *expected = (amount - remaining).saturating_mul(WORTH[0]);
        }
        Some(because("collects_debris", action))
    }

    fn explore(&self, home: &Planet) -> Option<Decision> {
        if !self.caps.expedition {
            return None;
        }
        let personality = self.profile.personality;
        let wants = sends_expeditions(personality)
            && (personality == Personality::Explorer || self.dice(12).is_multiple_of(4));
        if !wants || self.world.free_expedition_slots < 1 {
            return None;
        }
        let mut ships = BTreeMap::new();
        if home.count(Unit::Surveyor) > 0 {
            ships.insert(Unit::Surveyor, 1);
        }
        for unit in [Unit::SmallCargo, Unit::LargeCargo, Unit::LightFighter] {
            let sent = (home.count(unit) + 1) / 2;
            if sent > 0 {
                ships.insert(unit, sent);
            }
        }
        if capacity(&ships) < Unit::SmallCargo.spec().cargo {
            return None;
        }
        let target = Place {
            position: self.world.expedition_position,
            ..home.place
        };
        if self.is_flying("expedition", target) {
            return None;
        }
        let mut action = launch(home, "expedition", "expedition_slot", target, ships);
        if let Action::Launch { hold_seconds, .. } = &mut action {
            *hold_seconds = self.world.expedition_hold_seconds;
        }
        Some(because("explores", action))
    }

    // --- Market -------------------------------------------------------------

    /// Turns what lies idle into what is short, never below its worth, so that
    /// nobody gets rich on a bot.
    fn trade(&self) -> Option<Decision> {
        if !self.caps.trade || (self.world.free_fleet_slots < 1 && self.world.standing.is_empty()) {
            return None;
        }
        if !checks_market(self.profile, self.turn) {
            return None;
        }
        // A trader makes one decision per turn. Prefer an executable deal
        // over posting another offer, and never pool stock between colonies.
        let mut best = None;
        for (index, site) in self.world.planets.iter().enumerate() {
            if let Some((score, decision)) = self.trade_at(site, index == 0) {
                if best.as_ref().is_none_or(|(old, _)| score > *old) {
                    best = Some((score, decision));
                }
            }
        }
        best.map(|(_, decision)| decision)
    }

    fn trade_at(&self, home: &Planet, primary: bool) -> Option<(f64, Decision)> {
        let style = self.profile.personality;
        let trader = style == Personality::Trader;
        if home.attack_in.is_some() {
            return None;
        }
        // Work from this planet's production and plans, and the same public
        // order book a player sees. Never use another account's holdings.
        let mut wishes = Vec::new();
        self.wishes_for(home, primary, &mut wishes);
        let plan = wishes
            .iter()
            .filter(|wish| wish.energy <= home.energy.max(0) && self.allowed(&wish.action))
            .max_by(|a, b| a.score.total_cmp(&b.score))
            .map_or([0; 3], |wish| wish.cost);
        let fill = |k: usize| home.stock[k] as f64 / home.capacity[k].max(1) as f64;
        let pressure = |k: usize| {
            let deficit = plan[k].saturating_sub(home.stock[k]).max(0);
            let delay = deficit as f64 / home.per_hour[k].max(1) as f64;
            let priority = match (style, k) {
                (Personality::Aggressive | Personality::Explorer, 2) => 0.15,
                (Personality::Defensive, 0) | (Personality::Miner, 1) => 0.10,
                _ => 0.0,
            };
            1.0 - fill(k) + delay.min(8.0) / 10.0 + priority
        };
        let spare = |k: usize| {
            let reserve = plan[k].min(home.stock[k] / 2);
            let excess = (home.stock[k] - reserve).max(0);
            excess
                / if trader && fill(k) >= 0.85 {
                    3
                } else if trader {
                    4
                } else {
                    6
                }
        };
        let room = |k: usize| home.capacity[k].saturating_sub(home.stock[k]).max(0);
        // Compare executable value, not just lot size. Skip unreachable or
        // refused orders so one bad listing cannot hide the next best one.
        // Re-evaluate the escrowed lot even when no idle carrier remains.
        // Leave small changes alone and never churn the last five minutes.
        let fuel = |id| {
            self.world
                .market_fuel
                .get(&(home.id, id))
                .copied()
                .unwrap_or(0)
        };
        let aggressive = trader || style == Personality::Aggressive;
        let mut best = None;
        for own in self
            .world
            .standing
            .iter()
            .filter(|o| o.planet_id == home.id && o.since_change >= 1800 && o.remaining > 300)
        {
            let item = &own.terms;
            let (gives, wants) = (item.gives, item.wants);
            let per_ship = fuel(0);
            if per_ship < 0 || gives >= 3 || wants >= 3 {
                continue;
            }
            let estimated = per_ship
                .saturating_mul((item.gives_amount + 19999) / 20000)
                .min(own.reserved);
            let quote = Quote {
                gives,
                wants,
                lot: item.gives_amount,
                fee: own.fee,
                fuel: estimated,
                age: own.age,
                urgent: fill(gives) >= 0.85 || plan[wants] > home.stock[wants],
                aggressive,
            };
            let Some(price) = quote.price(self.world) else {
                continue;
            };
            let difference =
                (price - item.wants_amount).unsigned_abs() as f64 / item.wants_amount.max(1) as f64;
            if difference < 0.01 || price > room(wants) {
                continue;
            }
            let action = Action::Reprice {
                listing_id: item.id,
                old_amount: item.wants_amount,
                wanted_amount: price,
            };
            let score = -0.5 + difference.min(0.35);
            if self.allowed(&action) && best.as_ref().is_none_or(|(old, _)| score > *old) {
                best = Some((score, because("reprices_a_trade", action)));
            }
        }
        if self.world.free_fleet_slots < 1
            || home.stock[2] <= 0
            || (home.count(Unit::SmallCargo) == 0 && home.count(Unit::LargeCargo) == 0)
        {
            return best;
        }
        for offer in &self.world.market {
            let (buy, sell) = (offer.gives, offer.wants);
            if buy >= 3
                || sell >= 3
                || buy == sell
                || offer.gives_amount <= 0
                || offer.wants_amount <= 0
                || offer.gives_amount > room(buy)
                || offer.wants_amount > spare(sell)
            {
                continue;
            }
            let paid = i128::from(offer.wants_amount) * i128::from(WORTH[sell]);
            let received = i128::from(offer.gives_amount) * i128::from(WORTH[buy]);
            let transport = fuel(offer.id);
            if transport < 0
                || transport > home.stock[2] - if sell == 2 { offer.wants_amount } else { 0 }
            {
                continue;
            }
            let landed = paid + i128::from(transport) * i128::from(WORTH[2]);
            let gain = (received - landed) as f64 / landed as f64;
            let premium = self
                .world
                .market_history
                .get(&(buy, sell))
                .map_or(0, crate::pricing::signal);
            let fair_gain = gain + premium as f64 / 1000.0;
            let need = pressure(buy) - pressure(sell);
            if received < paid
                || gain < -0.025
                || (gain < 0.0 && need < 0.3)
                || (need < 0.1 && !(trader && gain >= 0.05 && fair_gain > 0.0 && need > -0.15))
            {
                continue;
            }
            let Some(ships) = trade_carriers(home, offer.wants_amount) else {
                continue;
            };
            let action = Action::Accept {
                planet_id: home.id,
                listing_id: offer.id,
                ships,
            };
            let score =
                need + fair_gain.min(1.0) + 0.1 * offer.gives_amount as f64 / room(buy) as f64;
            if self.allowed(&action) && best.as_ref().is_none_or(|(old, _)| score > *old) {
                best = Some((score, because("accepts_a_trade", action)));
            }
        }
        if best.is_some() || self.world.own_listings >= OPEN_LISTINGS {
            return best;
        }
        let hold = [Unit::LargeCargo, Unit::SmallCargo]
            .into_iter()
            .map(|unit| home.count(unit).saturating_mul(unit.spec().cargo) / 5 * 4)
            .max()?;
        if fuel(0) < 0 || fuel(-1) < 0 {
            return None;
        }
        // Compare all six directions. A thin or expensive market can make
        // the second-largest surplus the better sale.
        for gives in 0..3 {
            if fill(gives) < if trader { 0.25 } else { 0.6 } {
                continue;
            }
            for wants in 0..3 {
                if gives == wants
                    || room(wants) == 0
                    || self
                        .world
                        .standing
                        .iter()
                        .any(|o| o.terms.gives == gives && o.terms.wants == wants)
                {
                    continue;
                }
                let need = pressure(wants) - pressure(gives);
                if need < if trader { 0.13 } else { 0.30 } {
                    continue;
                }
                let history = self.world.market_history.get(&(gives, wants));
                let asks = history.map_or_else(
                    || {
                        self.world
                            .market
                            .iter()
                            .filter(|o| o.gives == gives && o.wants == wants)
                            .count() as i64
                    },
                    |h| h.open_count,
                );
                let urgent = fill(gives) >= 0.85 || plan[wants] > home.stock[wants];
                let failures = history.is_some_and(|h| h.own_expired > h.own_sales + 1);
                let split = !urgent && (asks >= 2 || failures);
                let lot = spare(gives).min(hold).min(300_000_000_000) / if split { 2 } else { 1 };
                let base = (lot * WORTH[gives] / WORTH[wants]).min(room(wants)) / 300 * 300;
                let mut lot = base * WORTH[wants] / WORTH[gives];
                let fee_rate = history.map_or(0, |h| h.fee_percent_milli);
                // Resize once when the premium would overfill the destination.
                for _ in 0..2 {
                    if lot < SMALLEST_TRADE {
                        break;
                    }
                    let loads = (lot + 19999) / 20000;
                    let fee = (i128::from(lot) * i128::from(fee_rate) / 100_000) as i64;
                    let reserve = fuel(-1).saturating_mul(loads);
                    if reserve > home.stock[2]
                        || lot + fee > home.stock[gives] - if gives == 2 { reserve } else { 0 }
                    {
                        break;
                    }
                    let quote = Quote {
                        gives,
                        wants,
                        lot,
                        fee,
                        fuel: fuel(0).saturating_mul(loads),
                        age: 0,
                        urgent,
                        aggressive,
                    };
                    let Some(price) = quote.price(self.world) else {
                        break;
                    };
                    if price > room(wants) {
                        lot =
                            (i128::from(lot) * i128::from(room(wants)) / i128::from(price)) as i64;
                        continue;
                    }
                    let Some(ships) = carriers(home, lot) else {
                        break;
                    };
                    let action = Action::Offer {
                        planet_id: home.id,
                        gives,
                        gives_amount: lot,
                        wants,
                        wants_amount: price,
                        ships,
                    };
                    let score = -2.0
                        + need.min(1.4) * 0.65
                        + history.map_or(0, crate::pricing::signal) as f64 / 1000.0;
                    if self.allowed(&action) && best.as_ref().is_none_or(|(old, _)| score > *old) {
                        best = Some((score, because("offers_a_trade", action)));
                    }
                    break;
                }
            }
        }
        best
    }
}

// Prefer closer destinations within each visible coordinate tier. Only the
// server can price a route with its universe-specific distances and engines.
fn distance_key(from: Place, to: Place) -> (u32, u32, u32) {
    (
        from.galaxy.abs_diff(to.galaxy),
        from.system.abs_diff(to.system),
        from.position.abs_diff(to.position),
    )
}

fn launch(
    from: &Planet,
    mission: &'static str,
    target_kind: &'static str,
    target: Place,
    ships: BTreeMap<Unit, i64>,
) -> Action {
    Action::Launch {
        planet_id: from.id,
        mission,
        target_kind,
        target,
        ships,
        cargo: [0; 3],
        hold_seconds: 0,
        expected: 0,
    }
}

fn affordable(stock: &Amounts, cost: &Amounts) -> bool {
    stock.iter().zip(cost).all(|(have, price)| have >= price)
}

/// Infinite for something that production alone never pays for.
fn hours_until(planet: &Planet, cost: &Amounts) -> f64 {
    (0..3)
        .map(|kind| {
            let missing = cost[kind] - planet.stock[kind];
            if missing <= 0 {
                0.0
            } else if planet.per_hour[kind] <= 0 || cost[kind] > planet.capacity[kind] {
                f64::INFINITY
            } else {
                missing as f64 / planet.per_hour[kind] as f64
            }
        })
        .fold(0.0, f64::max)
}

/// Worth per hour that the next level of each mine adds at this planet.
fn mine_gains(planet: &Planet) -> [(Building, f64); 3] {
    let (metal, crystal, deuterium) = (
        planet.level(Building::MetalMine),
        planet.level(Building::CrystalMine),
        planet.level(Building::DeuteriumSynthesizer),
    );
    let temperature = planet.max_temperature;
    let gain = |produced: &dyn Fn(i32) -> f64, level: i32| produced(level + 1) - produced(level);
    let gains = [
        gain(&|level| game_economy::metal_production(level, 1), metal),
        gain(&|level| game_economy::crystal_production(level, 1), crystal),
        gain(
            &|level| game_economy::deuterium_production(level, temperature, 1),
            deuterium,
        ),
    ];
    // Speed and settings, from what the planet really makes.
    let plain = worth(&[
        game_economy::metal_production(metal, 1) as i64,
        game_economy::crystal_production(crystal, 1) as i64,
        game_economy::deuterium_production(deuterium, temperature, 1) as i64,
    ]);
    let factor = if plain > 0 {
        (worth(&planet.per_hour) as f64 / plain as f64).clamp(1.0, 1_000.0)
    } else {
        1.0
    };
    [
        (Building::MetalMine, gains[0] * factor * WORTH[0] as f64),
        (Building::CrystalMine, gains[1] * factor * WORTH[1] as f64),
        (
            Building::DeuteriumSynthesizer,
            gains[2] * factor * WORTH[2] as f64,
        ),
    ]
}

fn mobile(units: &BTreeMap<Unit, i64>) -> BTreeMap<Unit, i64> {
    units
        .iter()
        .filter(|(unit, count)| unit.spec().is_mobile() && **count > 0)
        .map(|(unit, count)| (*unit, *count))
        .collect()
}

/// Built to fight, and not to carry, spy or shine.
fn fights_well(unit: Unit) -> bool {
    match unit.class() {
        UnitClass::Missile => false,
        UnitClass::Defence => true,
        UnitClass::Ship => {
            unit.spec().is_mobile()
                && !matches!(
                    unit,
                    Unit::SmallCargo
                        | Unit::LargeCargo
                        | Unit::Recycler
                        | Unit::EspionageProbe
                        | Unit::ColonyShip
                )
        }
    }
}

fn warships(units: &BTreeMap<Unit, i64>) -> BTreeMap<Unit, i64> {
    let mut ships = mobile(units);
    ships.retain(|unit, _| fights_well(*unit));
    ships
}

fn capacity(ships: &BTreeMap<Unit, i64>) -> i64 {
    ships
        .iter()
        .map(|(unit, count)| unit.spec().cargo.saturating_mul(*count))
        .sum()
}

/// Enough deuterium for a flight between two own planets in most cases. If it
/// is not, the game refuses the launch.
fn fuel_reserve(ships: &BTreeMap<Unit, i64>) -> i64 {
    ships
        .iter()
        .map(|(unit, count)| {
            let fuel = unit.spec().engines.iter().map(|engine| engine.fuel).max();
            fuel.unwrap_or(0).saturating_mul(*count)
        })
        .sum()
}

/// Lanchester's square law: what a force can deal times what it can take.
fn power(units: &BTreeMap<Unit, i64>) -> f64 {
    let (mut deals, mut takes) = (0.0, 0.0);
    for (unit, count) in units {
        let spec = unit.spec();
        if spec.fights() {
            deals += spec.weapon * *count as f64;
            takes += (spec.hull() + spec.shield) * *count as f64;
        }
    }
    (deals * takes).sqrt()
}

fn usable_report(target: &Target) -> Option<&Report> {
    target.report.as_ref().filter(|report| {
        (0..=REPORT_USABLE_SECONDS).contains(&report.age_seconds)
            && report.stock.iter().all(|amount| *amount >= 0)
    })
}

/// `None` if the probes did not see everything that fights.
fn report_power(report: &Report) -> Option<f64> {
    let mut all = report.ships.clone()?;
    if all.values().any(|count| *count < 0) {
        return None;
    }
    for (unit, count) in report.defences.as_ref()? {
        if *count < 0 {
            return None;
        }
        let total = all.entry(*unit).or_insert(0);
        *total = total.checked_add(*count)?;
    }
    Some(power(&all))
}

/// Cargo ships for these goods, if enough stand there.
fn carriers(planet: &Planet, amount: i64) -> Option<BTreeMap<Unit, i64>> {
    [Unit::LargeCargo, Unit::SmallCargo]
        .into_iter()
        .find_map(|unit| {
            let each = unit.spec().cargo;
            // The fuel is in the hold as well.
            let needed = amount.saturating_add(amount / 4).saturating_add(each - 1) / each;
            (needed > 0 && needed <= planet.count(unit)).then(|| [(unit, needed)].into())
        })
}

// Retain the same fuel margin as single-type shipments. Only mix when
// neither cargo class can carry the payment by itself.
pub fn trade_carriers(site: &Planet, amount: i64) -> Option<BTreeMap<Unit, i64>> {
    if let Some(ships) = carriers(site, amount) {
        return Some(ships);
    }
    let large = site.count(Unit::LargeCargo);
    let remaining =
        i128::from(amount) * 5 / 4 - i128::from(large) * i128::from(Unit::LargeCargo.spec().cargo);
    let each = i128::from(Unit::SmallCargo.spec().cargo);
    let small = i64::try_from((remaining + each - 1) / each).ok()?;
    (large > 0 && small > 0 && small <= site.count(Unit::SmallCargo))
        .then(|| [(Unit::LargeCargo, large), (Unit::SmallCargo, small)].into())
}
