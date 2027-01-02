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
        Action::Reprice {
            listing_id,
            wanted_amount,
            ..
        } => {
            assert!(world
                .standing
                .iter()
                .any(|offer| offer.terms.id == *listing_id));
            assert!(*wanted_amount > 0);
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

#[test]
fn crawlers_use_only_power_and_mine_sites_not_already_committed() {
    for (energy, mines, installed, queued, expected) in [
        (9, 15, 0, 0, 0),
        (39, 15, 2, 1, 2),
        (19, 15, 2, 1, 0),
        (200, 15, 23, 1, 1),
        (200, 15, 25, 0, 0),
        (200, 2, 4, 1, 1),
    ] {
        let mut world = grown();
        let home = &mut world.planets[0];
        for mine in [
            Building::MetalMine,
            Building::CrystalMine,
            Building::DeuteriumSynthesizer,
        ] {
            home.levels.insert(mine, mines);
        }
        home.energy = energy;
        home.units.insert(Unit::Excavator, installed);
        home.producing.insert(Unit::Excavator, queued);
        home.research.clear();
        home.buildings.clear();
        home.shipyard.retain(|one| one.item == Unit::Excavator);
        let action = decide(&world, &profile(Personality::Miner), 0).action;
        assert_affordable(&world, &action);
        if expected == 0 {
            assert_eq!(action, Action::Rest);
        } else {
            assert_eq!(
                action,
                Action::Produce {
                    planet_id: 1,
                    unit: Unit::Excavator,
                    quantity: expected
                }
            );
        }
    }
}

#[test]
fn explorers_build_a_pathfinder_and_send_one_per_expedition() {
    let mut world = grown();
    world.technologies.insert(Technology::ImpulseDrive, 5);
    world.technologies.insert(Technology::Astrophysics, 3);
    let mut home = planet(&[(Building::Shipyard, 6)], &world.technologies);
    home.research.clear();
    home.buildings.clear();
    home.shipyard.retain(|one| one.item == Unit::Surveyor);
    // Enough to order a scout, below the budget for a new combat group.
    home.stock = [15_000, 15_000, 8_000];
    world.planets[0] = home;
    let explorer = profile(Personality::Explorer);
    let action = decide(&world, &explorer, 0).action;
    assert_affordable(&world, &action);
    assert_eq!(
        action,
        Action::Produce {
            planet_id: 1,
            unit: Unit::Surveyor,
            quantity: 1
        }
    );
    world.planets[0].producing.insert(Unit::Surveyor, 1);
    assert_eq!(decide(&world, &explorer, 0).action, Action::Rest);
    world.planets[0].producing.clear();
    world.planets[0].units = [
        (Unit::Surveyor, 4),
        (Unit::SmallCargo, 6),
        (Unit::Excavator, 5),
    ]
    .into();
    let action = decide(&world, &explorer, 0).action;
    assert_affordable(&world, &action);
    assert!(
        matches!(action, Action::Launch {mission:"expedition",ships,..}
        if ships == [(Unit::SmallCargo,3),(Unit::Surveyor,1)].into())
    );
}

#[test]
fn reapers_collect_only_the_debris_that_recyclers_cannot_carry() {
    let mut world = grown();
    for (recyclers, amount, wanted, recovered) in [
        (0, 15_000, vec![(Unit::Salvager, 2)], 15_000),
        (1, 19_000, vec![(Unit::Recycler, 1)], 19_000),
        (
            1,
            21_000,
            vec![(Unit::Recycler, 1), (Unit::Salvager, 1)],
            21_000,
        ),
        (
            1,
            70_000,
            vec![(Unit::Recycler, 1), (Unit::Salvager, 2)],
            44_000,
        ),
    ] {
        world.planets[0].units = [
            (Unit::Recycler, recyclers),
            (Unit::Salvager, 2),
            (Unit::Surveyor, 1),
        ]
        .into();
        world.debris = vec![(HOME, amount)];
        let decision = decisions(&world, &profile(Personality::Aggressive))
            .into_iter()
            .find(|decision| decision.why == "collects_debris")
            .unwrap();
        assert_affordable(&world, &decision.action);
        let Action::Launch {
            mission: "harvest",
            ships,
            expected,
            ..
        } = decision.action
        else {
            panic!("no harvest")
        };
        assert_eq!(ships, wanted.into_iter().collect());
        assert_eq!(expected, recovered * WORTH[0]);
    }
}

#[test]
fn mature_raiders_develop_the_yard_and_research_to_build_a_reaper() {
    use Building::{CrystalMine, MetalMine, ResearchLab, RoboticsFactory, Shipyard};
    use Technology::{ArmourTechnology, HyperspaceDrive, HyperspaceTechnology};
    for personality in [Personality::Aggressive, Personality::Balanced] {
        let mut world = grown();
        world.technologies.extend([
            (ArmourTechnology, 7),
            (HyperspaceTechnology, 3),
            (HyperspaceDrive, 5),
        ]);
        let mut yard = 8;
        let mut steps = 0;
        loop {
            let mut home = planet(
                &[
                    (MetalMine, 24),
                    (CrystalMine, 24),
                    (ResearchLab, 9),
                    (RoboticsFactory, 8),
                    (Shipyard, yard),
                ],
                &world.technologies,
            );
            home.stock = [100_000_000; 3];
            home.capacity = [1_000_000_000; 3];
            // Isolate this technology path, retaining real offer prerequisites.
            home.buildings.retain(|offer| offer.item == Shipyard);
            home.research
                .retain(|offer| matches!(offer.item, ArmourTechnology | HyperspaceDrive));
            home.shipyard.retain(|offer| offer.item == Unit::Salvager);
            world.planets[0] = home;
            let action = decide(&world, &profile(personality), 0).action;
            assert_affordable(&world, &action);
            match action {
                Action::Build {
                    building: Shipyard, ..
                } => yard += 1,
                Action::Research { technology, .. } => {
                    *world.technologies.entry(technology).or_default() += 1
                }
                Action::Produce {
                    unit: Unit::Salvager,
                    ..
                } => break,
                other => panic!("unexpected decision: {other:?}"),
            }
            steps += 1;
            assert!(steps <= 4);
        }
        assert_eq!(
            (
                yard,
                world.technology(ArmourTechnology),
                world.technology(HyperspaceDrive)
            ),
            (10, 8, 6)
        );
    }
}

#[test]
fn old_bot_settings_keep_normal_play_and_do_not_authorize_spending() {
    let defaults = Capabilities::default();
    assert_eq!(
        serde_json::from_str::<Capabilities>("{}").unwrap(),
        defaults
    );
    assert!(
        defaults.colonize
            && defaults.attack
            && defaults.expedition
            && defaults.defend
            && defaults.spy
            && defaults.recycle
            && defaults.trade
    );
    assert!(!defaults.shop && !defaults.alliance_join && !defaults.alliance_create);
    assert!(!defaults.daily && defaults.badges && defaults.avatar);
    assert_eq!(defaults.daily_shop_budget, 0);
    let settings = serde_json::json!({"daily":true, "badges":false, "avatar":false});
    let extra: Capabilities = serde_json::from_value(settings).unwrap();
    assert_eq!(
        extra,
        Capabilities {
            daily: true,
            badges: false,
            avatar: false,
            ..defaults
        }
    );
    let custom: Capabilities =
        serde_json::from_str(r#"{"attack":false,"daily_shop_budget":42}"#).unwrap();
    assert_eq!(
        custom,
        Capabilities {
            attack: false,
            daily_shop_budget: 42,
            ..defaults
        }
    );
    assert_eq!(
        serde_json::to_value(custom).unwrap()["daily_shop_budget"],
        42
    );
    let world = grown();
    let bot = profile(Personality::Balanced);
    for turn in 0..20 {
        assert_eq!(
            decide(&world, &bot, turn),
            decide_with_capabilities(&world, &bot, turn, &defaults)
        );
    }
}

// Remove competing construction to make every allowed mission observable.
fn fleet_world() -> World {
    let mut world = grown();
    let home = &mut world.planets[0];
    home.buildings.clear();
    home.shipyard.clear();
    home.research.clear();
    home.units = [
        (Unit::SmallCargo, 50),
        (Unit::Cruiser, 50),
        (Unit::ColonyShip, 1),
        (Unit::Recycler, 1),
        (Unit::EspionageProbe, 25),
    ]
    .into();
    world
}

#[test]
fn independent_switches_gate_missions_without_blocking_eligible_alternatives() {
    let mut world = fleet_world();
    let me = profile(Personality::Aggressive);
    world.targets = vec![target(2, Some(report([50_000; 3], &[]))), target(3, None)];
    world.empty_places.push(Place {
        position: 4,
        ..HOME
    });
    world.free_colony_slots = 1;
    world.debris.push((
        Place {
            position: 5,
            ..HOME
        },
        12_000,
    ));
    let mut caps = Capabilities::default();
    let next = |caps: &Capabilities| decide_with_capabilities(&world, &me, 1, caps).why;
    // A verified, time-limited raid opportunity takes priority over a
    // permanent colony slot. Without permission, expansion is still possible.
    assert_eq!(next(&caps), "raids");
    caps.attack = false;
    assert_eq!(next(&caps), "founds_a_colony");
    caps.colonize = false;
    assert_eq!(next(&caps), "collects_debris");
    caps.recycle = false;
    assert_eq!(next(&caps), "spies");
    caps.spy = false;
    assert_eq!(next(&caps), "nothing_affordable");
    let explorer = profile(Personality::Explorer);
    assert_eq!(
        decide_with_capabilities(&world, &explorer, 1, &caps).why,
        "explores"
    );
    caps.expedition = false;
    assert_eq!(
        decide_with_capabilities(&world, &explorer, 1, &caps).action,
        Action::Rest
    );
    world.planets[0].stock = [800_000, 300_000, 10_000];
    let trader = profile(Personality::Trader);
    assert!((0..40).any(
        |turn| decide_with_capabilities(&world, &trader, turn, &caps).why == "offers_a_trade"
    ));
    world.market.push(MarketOffer {
        id: 7,
        gives: 2,
        gives_amount: 10_000,
        wants: 0,
        wants_amount: 30_000,
    });
    assert!((0..40).any(
        |turn| decide_with_capabilities(&world, &trader, turn, &caps).why == "accepts_a_trade"
    ));
    caps.trade = false;
    for turn in 0..40 {
        assert_eq!(
            decide_with_capabilities(&world, &trader, turn, &caps).action,
            Action::Rest
        );
    }
}

#[test]
fn incomplete_old_or_future_scans_never_authorize_raids_and_get_rechecked() {
    let mut world = fleet_world();
    let me = profile(Personality::Aggressive);
    for age in [-1, 1801, 300] {
        let mut scan = report([100_000; 3], &[]);
        scan.age_seconds = age;
        if age == 300 {
            scan.ships = None;
        }
        world.targets = vec![target(3, Some(scan))];
        let decision = decide(&world, &me, 1);
        assert!(matches!(
            decision.action,
            Action::Launch {
                mission: "espionage",
                ..
            }
        ));
        let caps = Capabilities {
            spy: false,
            ..Default::default()
        };
        assert_eq!(
            decide_with_capabilities(&world, &me, 1, &caps).action,
            Action::Rest
        );
    }
    world.targets = vec![
        target(3, Some(report([100_000; 3], &[(Unit::RocketLauncher, 5)]))),
        target(4, Some(report([100_000; 3], &[]))),
    ];
    let Action::Launch {
        mission: "attack",
        target,
        ships,
        ..
    } = decide(&world, &me, 1).action
    else {
        panic!("expected a raid")
    };
    assert_eq!(target.position, 4);
    assert!(ships[&Unit::Cruiser] < world.planets[0].count(Unit::Cruiser));
}

#[test]
fn a_lone_colony_uses_visible_debris_or_an_enabled_expedition_to_escape() {
    let mut world = fleet_world();
    let me = profile(Personality::Miner);
    let home = &mut world.planets[0];
    home.attack_in = Some(600);
    home.units.insert(Unit::SolarSatellite, 2);
    world.expedition_hold_seconds = 3600;
    world.debris.push((
        Place {
            position: 11,
            ..HOME
        },
        5000,
    ));
    let mut caps = Capabilities::default();
    let choice = decide_with_capabilities(&world, &me, 2, &caps);
    assert_eq!(choice.why, "saves_from_attack");
    assert!(matches!(
        choice.action,
        Action::Launch {
            mission: "harvest",
            ..
        }
    ));
    caps.recycle = false;
    let choice = decide_with_capabilities(&world, &me, 2, &caps);
    let Action::Launch {
        mission,
        cargo,
        hold_seconds,
        ships,
        ..
    } = choice.action
    else {
        panic!("no expedition");
    };
    assert_eq!(mission, "expedition");
    assert!(hold_seconds > 600 && cargo[2] > 0);
    assert!(!ships.contains_key(&Unit::SolarSatellite));
    assert_eq!(ships[&Unit::SmallCargo], 50);
    caps.expedition = false;
    assert_eq!(
        decide_with_capabilities(&world, &me, 2, &caps).action,
        Action::Rest
    );
    caps.expedition = true;
    world.free_expedition_slots = 0;
    assert_eq!(
        decide_with_capabilities(&world, &me, 2, &caps).action,
        Action::Rest
    );
}

#[test]
fn even_one_affordable_launcher_on_a_threatened_colony_precedes_a_raid() {
    let mut world = grown();
    let mut colony = world.planets[0].clone();
    colony.id = 2;
    colony.place.position = 12;
    colony.attack_in = Some(120);
    colony.stock = [2000, 0, 0];
    colony
        .shipyard
        .retain(|offer| offer.item == Unit::RocketLauncher);
    world.planets.push(colony);
    world.planets[0].units = [(Unit::Cruiser, 50), (Unit::SmallCargo, 20)].into();
    world.targets = vec![target(3, Some(report([50_000; 3], &[])))];
    let choice = decide(&world, &profile(Personality::Aggressive), 1);
    assert!(matches!(
        choice.action,
        Action::Produce {
            planet_id: 2,
            unit: Unit::RocketLauncher,
            quantity: 1
        }
    ));
}

#[test]
fn defence_saves_the_most_urgent_fleet_to_the_closest_available_refuge() {
    let mut world = fleet_world();
    for (id, position, incoming) in [(2, 8, Some(60)), (3, 15, None), (4, 9, None)] {
        let mut colony = world.planets[0].clone();
        colony.id = id;
        colony.place.position = position;
        colony.attack_in = incoming;
        world.planets.push(colony);
    }
    world.planets[0].attack_in = Some(900);
    let me = profile(Personality::Miner);
    assert!(matches!(
        decide(&world, &me, 0).action,
        Action::Launch {
            mission: "deploy",
            planet_id: 2,
            target: Place { position: 9, .. },
            ..
        }
    ));
    world.avoid.insert("launch:deploy:1:10:9".into());
    assert!(matches!(
        decide(&world, &me, 0).action,
        Action::Launch {
            mission: "deploy",
            planet_id: 2,
            target: Place { position: 15, .. },
            ..
        }
    ));
    let caps = Capabilities {
        defend: false,
        ..Default::default()
    };
    assert_eq!(
        decide_with_capabilities(&world, &me, 0, &caps).action,
        Action::Rest
    );
    let mut yard = grown();
    let home = &mut yard.planets[0];
    home.attack_in = Some(120);
    home.buildings.clear();
    home.research.clear();
    home.shipyard
        .retain(|offer| offer.item == Unit::RocketLauncher);
    assert_eq!(decide(&yard, &me, 0).why, "defends");
    assert_eq!(
        decide_with_capabilities(&yard, &me, 0, &caps).action,
        Action::Rest
    );
}

#[test]
fn enabling_caps_never_turns_a_peaceful_profile_hostile() {
    let mut world = fleet_world();
    world.targets = vec![target(3, None), target(2, Some(report([80_000; 3], &[])))];
    for personality in [
        Personality::Defensive,
        Personality::Miner,
        Personality::Trader,
        Personality::Explorer,
    ] {
        for turn in 0..16 {
            let action = decide_with_capabilities(
                &world,
                &profile(personality),
                turn,
                &Capabilities::default(),
            )
            .action;
            assert!(!matches!(
                action,
                Action::Launch {
                    mission: "espionage" | "attack",
                    ..
                }
            ));
        }
    }
}

#[test]
fn harvesting_compares_only_the_amount_that_fits_and_breaks_ties_by_distance() {
    let mut world = fleet_world();
    world.debris = vec![
        (
            Place {
                position: 6,
                ..HOME
            },
            5_000,
        ),
        (
            Place {
                position: 1,
                ..HOME
            },
            100_000,
        ),
        (
            Place {
                position: 9,
                ..HOME
            },
            20_000,
        ),
    ];
    let decision = decide(&world, &profile(Personality::Aggressive), 1);
    assert!(matches!(
        decision.action,
        Action::Launch {
            mission: "harvest",
            target: Place { position: 9, .. },
            ..
        }
    ));
}

#[test]
fn traders_compare_rates_and_skip_infeasible_lots() {
    let mut world = grown();
    world.planets[0].stock = [800_000, 400_000, 10_000];
    world.planets[0].units = [(Unit::SmallCargo, 20)].into();
    let sale = |id, gives_amount, wants_amount| MarketOffer {
        id,
        gives: 2,
        gives_amount,
        wants: 0,
        wants_amount,
    };
    world.market = vec![
        sale(1, 20000, 60000),
        sale(2, 10000, 24000),
        sale(3, 50000, 90000),
        sale(4, 1000000, 1000),
    ];
    let trader = profile(Personality::Trader);
    let accepted = |p| {
        decisions(&world, &profile(p))
            .into_iter()
            .filter_map(|d| match d.action {
                Action::Accept { listing_id, .. } => Some(listing_id),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let deals = accepted(trader.personality);
    assert!(deals.len() > accepted(Personality::Miner).len());
    assert!(deals.iter().all(|id| *id == 2));
}

#[test]
fn trader_can_pay_from_a_colony_with_a_mixed_fleet_but_cannot_pool_ships() {
    let mut world = grown();
    let mut colony = world.planets[0].clone();
    colony.id = 42;
    colony.stock = [800_000, 400_000, 10_000];
    colony.units = [(Unit::SmallCargo, 1), (Unit::LargeCargo, 1)].into();
    world.planets[0].units = [(Unit::SmallCargo, 1)].into();
    world.planets.push(colony);
    world.market = vec![MarketOffer {
        id: 8,
        gives: 2,
        gives_amount: 10_000,
        wants: 0,
        wants_amount: 24_000,
    }];
    let accepts = |world: &World| {
        decisions(world, &profile(Personality::Trader))
            .into_iter()
            .any(|d| {
                matches!(d.action, Action::Accept { planet_id: 42, listing_id: 8, ships }
            if ships == [(Unit::LargeCargo, 1), (Unit::SmallCargo, 1)].into())
            })
    };
    assert!(accepts(&world));
    world.planets[1].units.remove(&Unit::SmallCargo);
    assert!(!accepts(&world));
}

#[test]
fn traders_compete_on_lot_size_and_price_without_dumping_stock() {
    let mut world = grown();
    let home = &mut world.planets[0];
    home.stock = [750_000, 400_000, 100_000];
    home.units = [(Unit::LargeCargo, 20)].into();
    home.buildings.clear();
    home.research.clear();
    home.shipyard.clear();
    let quote = |w: &World| {
        decisions(w, &profile(Personality::Trader))
            .into_iter()
            .find_map(|d| match d.action {
                Action::Offer {
                    gives: 0,
                    wants: 2,
                    gives_amount,
                    wants_amount,
                    ..
                } => Some((gives_amount, wants_amount * 3000 / gives_amount)),
                _ => None,
            })
            .unwrap()
    };
    let solo = quote(&world);
    assert_eq!(solo.1, 1000);
    for id in 1..=2 {
        world.market.push(MarketOffer {
            id,
            gives: 0,
            gives_amount: 30000,
            wants: 2,
            wants_amount: 10400,
        });
    }
    let busy = quote(&world);
    assert!(busy.0 < solo.0);
    assert!((1000..1040).contains(&busy.1));
    world.planets[0].stock[0] = 990_000;
    let full = quote(&world);
    assert!(full.0 > busy.0);
    assert_eq!(full.1, 1000);
}

#[test]
fn distant_home_does_not_strand_ships_on_local_colonies() {
    let mut world = fleet_world();
    let mut base = world.planets[0].clone();
    base.id = 2;
    base.place.system = 70;
    world.planets.push(base);
    let at = Place {
        position: 9,
        system: 70,
        ..HOME
    };
    world.targets = vec![Target {
        place: at,
        report: Some(report([80_000; 3], &[])),
    }];
    let raider = profile(Personality::Aggressive);
    let local = decide(&world, &raider, 3);
    assert_affordable(&world, &local.action);
    assert!(matches!(
        local.action,
        Action::Launch {
            planet_id: 2,
            mission: "attack",
            ..
        }
    ));
    world.planets[1].stock[2] = 0;
    assert!(matches!(
        decide(&world, &raider, 3).action,
        Action::Launch {
            planet_id: 1,
            mission: "attack",
            ..
        }
    ));
    world.planets[1].stock[2] = 100_000;
    world.planets[0].units.clear();
    world.targets[0].report.as_mut().unwrap().ships = None;
    world.targets[0].report.as_mut().unwrap().age_seconds = 600;
    assert!(matches!(
        decide(&world, &raider, 3).action,
        Action::Launch {
            planet_id: 2,
            mission: "espionage",
            ..
        }
    ));
    world.targets.clear();
    world.debris.push((at, 50_000));
    assert!(matches!(
        decide(&world, &raider, 3).action,
        Action::Launch {
            planet_id: 2,
            mission: "harvest",
            ..
        }
    ));
    world.free_fleet_slots = 1;
    assert_eq!(decide(&world, &raider, 3).action, Action::Rest);
}

#[test]
fn settlers_take_seed_materials_to_a_nearby_available_slot() {
    let mut world = fleet_world();
    let near = Place {
        position: 6,
        ..HOME
    };
    let far = Place {
        system: 111,
        ..HOME
    };
    world.free_colony_slots = 1;
    world.empty_places = vec![far, near];
    let miner = profile(Personality::Miner);
    let decision = decide(&world, &miner, 0);
    world.empty_places.reverse();
    assert_eq!(decision, decide(&world, &miner, 0));
    assert_affordable(&world, &decision.action);
    let Action::Launch {
        mission: "colonize",
        target,
        cargo,
        ..
    } = decision.action
    else {
        panic!("no colony flight");
    };
    assert_eq!(target, near);
    assert!(cargo[0] > cargo[1] && cargo[1] > 0 && cargo[2] == 0);
    assert!(cargo.iter().sum::<i64>() < Unit::ColonyShip.spec().cargo);
    world.avoid.insert(decision.action.key());
    assert!(matches!(decide(&world,&miner,0).action,Action::Launch{target,..} if target==far));
}

#[test]
fn shipments_cover_actual_shortfalls_only_when_safe_and_useful() {
    let mut world = fleet_world();
    world.planets[0].units = [(Unit::LargeCargo, 5)].into();
    let mut colony = world.planets[0].clone();
    colony.id = 2;
    colony.place.position = 9;
    colony.stock = [0, 80_000, 20_000];
    colony.per_hour = [0, 100, 100];
    colony.units.clear();
    let cost = Building::MetalMine.cost(16).unwrap();
    colony.buildings.push(Offer {
        item: Building::MetalMine,
        cost,
    });
    let target = colony.place;
    world.planets.push(colony);
    let miner = profile(Personality::Miner);
    let action = decide(&world, &miner, 0).action;
    assert_affordable(&world, &action);
    assert!(
        matches!(action,Action::Launch{mission:"transport",planet_id:1,target:at,cargo,expected,..}
        if at==target && cargo==[cost.metal,0,0] && expected==worth(&cargo))
    );
    let off = Capabilities {
        trade: false,
        ..Capabilities::default()
    };
    assert_eq!(
        decide_with_capabilities(&world, &miner, 0, &off).action,
        Action::Rest
    );
    world.fleets.push(Fleet {
        mission: "transport".into(),
        target,
        ships: BTreeMap::new(),
    });
    assert_eq!(decide(&world, &miner, 0).action, Action::Rest);
    world.fleets.clear();
    world.planets[1].attack_in = Some(300);
    assert_eq!(decide(&world, &miner, 0).action, Action::Rest);
    world.planets[1].attack_in = None;
    world.planets[1].per_hour[0] = cost.metal;
    assert_eq!(decide(&world, &miner, 0).action, Action::Rest);
    world.planets[1].per_hour[0] = 0;
    world.planets[0].stock[0] = cost.metal;
    assert_eq!(decide(&world, &miner, 0).action, Action::Rest);
}

#[test]
fn trader_learns_prices_and_respects_fuel_fees_and_market_caps() {
    let mut world = grown();
    let home = &mut world.planets[0];
    home.stock = [750_000, 400_000, 100_000];
    home.units = [(Unit::LargeCargo, 20)].into();
    home.buildings.clear();
    home.research.clear();
    home.shipyard.clear();
    let id = home.id;
    world.market_fuel.insert((id, 0), 30);
    let history = PairHistory {
        ratio_factor_milli: 2000,
        fee_percent_milli: 10_000,
        ..Default::default()
    };
    let quote = |h: PairHistory| {
        let mut w = world.clone();
        w.market_history.insert((0, 2), h);
        decisions(&w, &profile(Personality::Trader))
            .into_iter()
            .find_map(|d| match d.action {
                Action::Offer {
                    gives: 0,
                    wants: 2,
                    gives_amount,
                    wants_amount,
                    ..
                } => Some(wants_amount * 3000 / gives_amount),
                _ => None,
            })
    };
    let normal = quote(history.clone()).unwrap();
    assert!(normal > 1100);
    let strong = PairHistory {
        demand: 900_000,
        recent_trades: 10,
        recent_price_milli: Some(1100),
        previous_trades: 10,
        previous_price_milli: Some(1020),
        ..history.clone()
    };
    let falling = PairHistory {
        previous_price_milli: Some(1200),
        ..strong.clone()
    };
    assert!(quote(strong) > quote(falling));
    assert!(
        quote(PairHistory {
            own_sales: 6,
            ..history.clone()
        })
        .unwrap()
            > normal
    );
    assert!(
        quote(PairHistory {
            own_expired: 4,
            ..history.clone()
        })
        .unwrap()
            < normal
    );
    assert_eq!(
        quote(PairHistory {
            ratio_factor_milli: 1000,
            ..history
        }),
        None
    );
}

#[test]
fn repricing_uses_escrow_and_skips_recent_or_expiring_quotes() {
    let mut world = grown();
    world.free_fleet_slots = 0;
    world.planets[0].units.clear();
    world.planets[0].stock = [500_000, 400_000, 100_000];
    world.own_listings = 2;
    world.standing.push(StandingOffer {
        planet_id: world.planets[0].id,
        age: 7200,
        since_change: 1800,
        remaining: 3600,
        terms: MarketOffer {
            id: 44,
            gives: 0,
            wants: 2,
            gives_amount: 30_000,
            wants_amount: 12000,
        },
        fee: 3000,
        reserved: 200,
    });
    let changes = |w: &World| {
        decisions(w, &profile(Personality::Trader))
            .into_iter()
            .any(|d| {
                matches!(
                    d.action,
                    Action::Reprice {
                        listing_id: 44,
                        wanted_amount: 11000,
                        ..
                    }
                )
            })
    };
    assert!(changes(&world));
    world.standing[0].since_change = 1799;
    assert!(!changes(&world));
    world.standing[0].since_change = 3600;
    world.standing[0].remaining = 299;
    assert!(!changes(&world));
}

#[test]
fn a_better_gross_deal_can_lose_after_travel_costs() {
    let mut w = grown();
    let p = &mut w.planets[0];
    p.stock = [800_000, 400_000, 10_000];
    p.units = [(Unit::LargeCargo, 8)].into();
    w.market = vec![
        MarketOffer {
            id: 1,
            gives: 2,
            gives_amount: 10_000,
            wants: 0,
            wants_amount: 27_000,
        },
        MarketOffer {
            id: 2,
            gives: 2,
            gives_amount: 10_000,
            wants: 0,
            wants_amount: 28_000,
        },
    ];
    w.market_fuel.insert((p.id, 1), 2000);
    w.market_fuel.insert((p.id, 2), 5);
    let orders = decisions(&w, &profile(Personality::Trader));
    assert!(orders
        .iter()
        .any(|d| matches!(d.action, Action::Accept { listing_id: 2, .. })));
    assert!(!orders
        .iter()
        .any(|d| matches!(d.action, Action::Accept { listing_id: 1, .. })));
}
