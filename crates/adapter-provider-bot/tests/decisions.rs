//! Decisions of computer players, without any database.

use std::collections::{BTreeMap, BTreeSet};

use adapter_provider_bot::*;
use game_economy::{Building, Location, Requirement, Technology, Unit};

const HOME: Place = Place {
    galaxy: 1,
    system: 10,
    position: 7,
};

fn profile(personality: Personality) -> Profile {
    Profile {
        personality,
        difficulty: 10,
        seed: 42,
    }
}

/// A planet with every offer that its levels allow, at the prices of the game.
fn planet(levels: &[(Building, i32)], technologies: &BTreeMap<Technology, i32>) -> Planet {
    let levels: BTreeMap<_, _> = levels.iter().copied().collect();
    let level = |building: Building| levels.get(&building).copied().unwrap_or(0);
    let technology = |one: Technology| technologies.get(&one).copied().unwrap_or(0);
    let met = |requirements: &[Requirement]| {
        requirements.iter().all(|one| match *one {
            Requirement::Building(building, wanted) => level(building) >= wanted,
            Requirement::Technology(one, wanted) => technology(one) >= wanted,
        })
    };
    Planet {
        id: 1,
        place: HOME,
        stock: [100_000; 3],
        capacity: [1_000_000; 3],
        per_hour: [3_000, 1_500, 700],
        energy: 200,
        max_temperature: 30,
        units: BTreeMap::new(),
        building: Vec::new(),
        producing: BTreeMap::new(),
        buildings: Building::ALL
            .iter()
            .filter(|one| one.allowed_on(Location::Planet) && met(one.requirements()))
            .map(|one| Offer {
                item: *one,
                cost: one.cost(level(*one) + 1).unwrap(),
            })
            .collect(),
        research: Technology::ALL
            .iter()
            .filter(|one| met(one.requirements()))
            .map(|one| Offer {
                item: *one,
                cost: one.cost(technology(*one) + 1).unwrap(),
            })
            .collect(),
        shipyard: Unit::ALL
            .iter()
            .filter(|one| met(one.spec().requirements))
            .map(|one| Offer {
                item: *one,
                cost: one.spec().cost,
            })
            .collect(),
        attack_in: None,
        levels,
    }
}

fn grown() -> World {
    let technologies: BTreeMap<_, _> = [
        (Technology::EnergyTechnology, 5),
        (Technology::CombustionDrive, 6),
        (Technology::ImpulseDrive, 4),
        (Technology::EspionageTechnology, 4),
        (Technology::LaserTechnology, 5),
        (Technology::Astrophysics, 1),
    ]
    .into();
    World {
        planets: vec![planet(
            &[
                (Building::MetalMine, 15),
                (Building::CrystalMine, 13),
                (Building::DeuteriumSynthesizer, 10),
                (Building::SolarPlant, 15),
                (Building::RoboticsFactory, 5),
                (Building::Shipyard, 5),
                (Building::ResearchLab, 5),
            ],
            &technologies,
        )],
        technologies,
        free_fleet_slots: 5,
        free_expedition_slots: 1,
        expedition_position: 16,
        max_units_per_order: 100_000,
        ..World::default()
    }
}

fn report(stock: Amounts, defences: &[(Unit, i64)]) -> Report {
    Report {
        age_seconds: 60,
        stock,
        ships: Some(BTreeMap::new()),
        defences: Some(defences.iter().copied().collect()),
    }
}

fn target(position: i32, report: Option<Report>) -> Target {
    Target {
        place: Place { position, ..HOME },
        report,
    }
}

fn decisions(world: &World, profile: &Profile) -> Vec<Decision> {
    (0..300).map(|turn| decide(world, profile, turn)).collect()
}

/// Whatever is ordered can be paid from the planet and is on offer there.
fn assert_affordable(world: &World, action: &Action) {
    let on = |id: i32| world.planets.iter().find(|one| one.id == id).unwrap();
    let pays = |planet: &Planet, cost: Amounts, energy: i64| {
        assert!(
            (0..3).all(|kind| cost[kind] <= planet.stock[kind]) && energy <= planet.energy.max(0),
            "{action:?} costs {cost:?}, there is {:?}",
            planet.stock
        );
    };
    let has = |planet: &Planet, ships: &BTreeMap<Unit, i64>| {
        for (unit, count) in ships {
            assert!((1..=planet.count(*unit)).contains(count), "{action:?}");
        }
    };
    match action {
        Action::Rest => {}
        Action::Build {
            planet_id,
            building,
        } => {
            let planet = on(*planet_id);
            let offer = planet.buildings.iter().find(|one| one.item == *building);
            let cost = offer.expect("not on offer").cost;
            pays(planet, amounts(&cost), cost.energy);
        }
        Action::Research {
            planet_id,
            technology,
        } => {
            let planet = on(*planet_id);
            let offer = planet.research.iter().find(|one| one.item == *technology);
            let cost = offer.expect("not on offer").cost;
            pays(planet, amounts(&cost), cost.energy);
        }
        Action::Produce {
            planet_id,
            unit,
            quantity,
        } => {
            let planet = on(*planet_id);
            let offer = planet.shipyard.iter().find(|one| one.item == *unit);
            let cost = amounts(&offer.expect("not on offer").cost);
            pays(planet, cost.map(|one| one * quantity), 0);
        }
        Action::Launch {
            planet_id,
            ships,
            cargo,
            ..
        } => {
            has(on(*planet_id), ships);
            pays(on(*planet_id), *cargo, 0);
        }
        Action::Offer {
            planet_id,
            gives,
            gives_amount,
            wants,
            wants_amount,
            ships,
        } => {
            has(on(*planet_id), ships);
            assert!(gives_amount <= &on(*planet_id).stock[*gives]);
            assert!(gives_amount * WORTH[*gives] <= wants_amount * WORTH[*wants]);
        }
        Action::Accept {
            planet_id,
            listing_id,
            ships,
        } => {
            has(on(*planet_id), ships);
            let offer = world.market.iter().find(|one| one.id == *listing_id);
            let offer = offer.unwrap();
            assert!(
                offer.wants_amount * WORTH[offer.wants] <= offer.gives_amount * WORTH[offer.gives]
            );
        }
    }
}

#[test]
fn the_same_seed_turn_and_state_give_the_same_decision() {
    let mut world = grown();
    world.planets[0].units = [(Unit::Cruiser, 50), (Unit::EspionageProbe, 5)].into();
    world.targets = vec![target(3, None)];
    for personality in Personality::ALL {
        let mut me = profile(personality);
        me.difficulty = 3;
        assert_eq!(decisions(&world, &me), decisions(&world.clone(), &me));
        let other = Profile { seed: 43, ..me };
        assert_ne!(decisions(&world, &me), decisions(&world, &other));
    }
}

#[test]
fn every_decision_is_on_offer_and_paid_for() {
    let mut worlds = vec![World::default(), grown()];
    let mut bare = grown();
    bare.planets[0] = planet(&[], &BTreeMap::new());
    bare.technologies.clear();
    worlds.push(bare);
    let mut trading = grown();
    trading.planets[0].units = [(Unit::SmallCargo, 200), (Unit::Cruiser, 20)].into();
    trading.planets[0].stock = [900_000, 300_000, 20_000];
    trading.market = vec![
        MarketOffer {
            id: 7,
            gives: 2,
            gives_amount: 10_000,
            wants: 0,
            wants_amount: 30_000,
        },
        MarketOffer {
            id: 8,
            gives: 2,
            gives_amount: 10_000,
            wants: 0,
            wants_amount: 40_000,
        },
    ];
    worlds.push(trading);
    for world in &worlds {
        for stock in [None, Some([0; 3]), Some([500, 100, 0])] {
            let mut world = world.clone();
            if let (Some(stock), Some(home)) = (stock, world.planets.first_mut()) {
                home.stock = stock;
            }
            for personality in Personality::ALL {
                for difficulty in [1, 5, 10] {
                    let me = Profile {
                        difficulty,
                        ..profile(personality)
                    };
                    for decision in decisions(&world, &me) {
                        assert_affordable(&world, &decision.action);
                        // Never a trade at a loss.
                        assert!(!matches!(
                            decision.action,
                            Action::Accept { listing_id: 8, .. }
                        ));
                    }
                }
            }
        }
    }
}

#[test]
fn a_new_planet_starts_with_its_mines() {
    let mut world = grown();
    world.technologies.clear();
    world.planets[0] = planet(&[], &BTreeMap::new());
    world.planets[0].stock = [500, 500, 0];
    world.planets[0].per_hour = [30, 15, 0];
    world.planets[0].capacity = [10_000; 3];
    world.planets[0].energy = 0;
    for personality in Personality::ALL {
        assert!(matches!(
            decide(&world, &profile(personality), 1).action,
            Action::Build {
                building: Building::MetalMine
                    | Building::CrystalMine
                    | Building::DeuteriumSynthesizer
                    | Building::SolarPlant,
                ..
            }
        ));
    }
    // Without energy no mine is worth anything.
    world.planets[0].energy = -10;
    assert!(matches!(
        decide(&world, &profile(Personality::Miner), 1).action,
        Action::Build {
            building: Building::SolarPlant,
            ..
        }
    ));
}

#[test]
fn a_full_store_is_spent_or_enlarged() {
    let mut world = grown();
    world.planets[0].capacity = [100_000; 3];
    for personality in Personality::ALL {
        let idle = decisions(&world, &profile(personality))
            .iter()
            .filter(|one| one.action == Action::Rest)
            .count();
        assert_eq!(idle, 0, "{personality:?} does nothing with full stores");
    }
}

#[test]
fn a_planet_without_fields_still_uses_its_shipyard_and_laboratory() {
    let mut world = grown();
    world.planets[0].buildings.clear();
    for personality in Personality::ALL {
        let kinds: BTreeSet<_> = decisions(&world, &profile(personality))
            .iter()
            .map(|one| one.action.kind())
            .collect();
        assert!(kinds.contains("produce") || kinds.contains("research"));
        assert!(!kinds.contains("build"));
    }
}

#[test]
fn an_attacked_bot_saves_its_fleet_or_spends_its_stock() {
    let mut world = grown();
    let home = &mut world.planets[0];
    home.units = [(Unit::SmallCargo, 30), (Unit::Cruiser, 10)].into();
    home.attack_in = Some(900);
    for personality in Personality::ALL {
        let spent = decisions(&world, &profile(personality));
        assert!(spent
            .iter()
            .all(|one| !matches!(one.action, Action::Launch { .. })));
        assert!(spent
            .iter()
            .any(|one| one.why == "defends" && matches!(one.action, Action::Produce { .. })));
    }

    let mut colony = world.planets[0].clone();
    colony.id = 2;
    colony.place.position = 9;
    colony.attack_in = None;
    colony.units.clear();
    world.planets.push(colony);
    let saved = decide(&world, &profile(Personality::Miner), 5);
    assert_eq!(saved.why, "saves_from_attack");
    let Action::Launch {
        mission,
        target,
        ships,
        cargo,
        ..
    } = &saved.action
    else {
        panic!("{saved:?}");
    };
    assert_eq!((*mission, target.position), ("deploy", 9));
    assert_eq!(ships, &world.planets[0].units);
    assert!(cargo[2] > 0 && cargo.iter().sum::<i64>() <= 30 * 5_000 + 10 * 800);
    assert_affordable(&world, &saved.action);
}

#[test]
fn raids_need_a_fresh_full_report_and_a_clear_advantage() {
    let mut world = grown();
    world.planets[0].units = [(Unit::Cruiser, 50), (Unit::LargeCargo, 20)].into();
    let rich = [200_000, 100_000, 50_000];
    let raids = |world: &World, personality| {
        decisions(world, &profile(personality))
            .into_iter()
            .filter_map(|one| match one.action {
                Action::Launch {
                    mission: "attack",
                    target,
                    expected,
                    ..
                } => Some((target.position, expected)),
                _ => None,
            })
            .collect::<BTreeSet<_>>()
    };
    world.targets = vec![
        target(1, Some(report([300; 3], &[]))),
        target(2, Some(report(rich, &[(Unit::RocketLauncher, 10)]))),
        target(3, Some(report([900_000; 3], &[(Unit::PlasmaTurret, 100)]))),
    ];
    let mut unseen = report([900_000; 3], &[]);
    unseen.defences = None;
    world.targets.push(target(4, Some(unseen)));
    let mut old = report([900_000; 3], &[]);
    old.age_seconds = 24 * 3_600;
    world.targets.push(target(5, Some(old)));
    assert_eq!(
        raids(&world, Personality::Aggressive)
            .into_iter()
            .collect::<Vec<_>>(),
        [(2, worth(&rich) / 2)]
    );
    for peaceful in [
        Personality::Miner,
        Personality::Trader,
        Personality::Defensive,
        Personality::Explorer,
    ] {
        assert!(raids(&world, peaceful).is_empty(), "{peaceful:?}");
    }
    // One fleet is enough, and a refused target is left alone.
    world.fleets = vec![Fleet {
        mission: "attack".to_string(),
        target: world.targets[1].place,
        ships: BTreeMap::new(),
    }];
    assert!(raids(&world, Personality::Aggressive).is_empty());
    world.fleets.clear();
    world.avoid.insert("launch:attack:1:10:2".to_string());
    assert!(raids(&world, Personality::Aggressive).is_empty());
}

#[test]
fn a_bot_never_rests_through_the_whole_day_and_never_plays_asleep() {
    let schedule = Schedule {
        active_from_hour: 22,
        active_hours: 6,
        actions_per_hour: 6,
    };
    assert!(schedule.is_active(23 * 3_600) && schedule.is_active(3 * 3_600));
    assert!(!schedule.is_active(4 * 3_600) && !schedule.is_active(21 * 3_600));
    let (mut now, mut awake) = (12 * 3_600, 0);
    let days = 20;
    for turn in 0.. {
        now += schedule.seconds_to_next_turn(now % DAY_SECONDS, 9, turn);
        if now > days * DAY_SECONDS {
            break;
        }
        assert!(schedule.is_active(now % DAY_SECONDS), "asleep at {now}");
        awake += 1;
    }
    let expected = days * 6 * 6;
    assert!(
        (expected * 8 / 10..=expected * 12 / 10).contains(&awake),
        "{awake}"
    );
}

#[test]
fn personalities_have_one_name_each() {
    for one in Personality::ALL {
        assert_eq!(Personality::parse(one.as_str()), Some(one));
    }
    assert_eq!(Personality::parse("Miner"), None);
}
