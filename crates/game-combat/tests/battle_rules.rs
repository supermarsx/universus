//! The combat rules of the specification, through the public interface.

use game_combat::{
    resolve_battle, Battle, BattleOutcome, BattleReport, CombatError, CombatRules,
    CombatTechnology, Combatant, Loot, PlanetStock,
};
use game_economy::Unit;

const NO_LOOT: Loot = Loot {
    metal: 0,
    crystal: 0,
    deuterium: 0,
};

fn fleet(units: &[(Unit, i64)]) -> Combatant {
    Combatant {
        units: units.iter().copied().collect(),
        ..Combatant::default()
    }
}

fn battle(attacker: &[(Unit, i64)], defender: &[(Unit, i64)]) -> Battle {
    Battle {
        attackers: vec![fleet(attacker)],
        defenders: vec![fleet(defender)],
        stock: PlanetStock {
            metal: 1_000_000,
            crystal: 600_000,
            deuterium: 200_000,
        },
    }
}

fn resolve(battle: &Battle, seed: u8) -> BattleReport {
    resolve_battle(battle, &CombatRules::default(), &[seed; 32]).unwrap()
}

/// CMB-014.
#[test]
fn one_deathstar_beats_a_hundred_light_fighters() {
    for seed in 0..=255 {
        let report = resolve(
            &battle(&[(Unit::Deathstar, 1)], &[(Unit::LightFighter, 100)]),
            seed,
        );
        assert_eq!(report.outcome, BattleOutcome::Attacker, "seed {seed}");
        assert_eq!(report.attackers[0].units[&Unit::Deathstar].lost, 0);
        let report = resolve(
            &battle(&[(Unit::LightFighter, 100)], &[(Unit::Deathstar, 1)]),
            seed,
        );
        assert_eq!(report.outcome, BattleOutcome::Defender, "seed {seed}");
    }
}

/// CMB-007: a deathstar averages 200 shots a round against light fighters,
/// one without rapid fire.
#[test]
fn rapid_fire_occurs_and_can_be_switched_off() {
    let battle = battle(&[(Unit::Deathstar, 1)], &[(Unit::LightFighter, 10_000)]);
    let mut shots = 0;
    for seed in 0..=255 {
        shots += resolve(&battle, seed).rounds[0].attackers.shots;
        let plain = CombatRules {
            rapid_fire: false,
            ..CombatRules::default()
        };
        let report = resolve_battle(&battle, &plain, &[seed; 32]).unwrap();
        assert!(report.rounds.iter().all(|round| round.attackers.shots == 1));
    }
    let average = shots as f64 / 256.0;
    // Standard error is 200 / sqrt(256) = 12.5.
    assert!((150.0..250.0).contains(&average), "{average}");
}

/// CMB-004: both sides destroy each other in the same round only if units
/// that are shot down still fire.
#[test]
fn fire_is_simultaneous() {
    let duel = battle(&[(Unit::Deathstar, 1)], &[(Unit::Deathstar, 1)]);
    let duel = Battle {
        attackers: vec![Combatant {
            technology: CombatTechnology {
                weapons: 1_000,
                ..CombatTechnology::default()
            },
            ..duel.attackers[0].clone()
        }],
        defenders: vec![Combatant {
            technology: CombatTechnology {
                weapons: 1_000,
                ..CombatTechnology::default()
            },
            ..duel.defenders[0].clone()
        }],
        ..duel
    };
    for seed in 0..32 {
        let report = resolve(&duel, seed);
        assert_eq!(report.rounds.len(), 1);
        assert_eq!(report.attackers[0].units[&Unit::Deathstar].survived, 0);
        assert_eq!(report.defenders[0].units[&Unit::Deathstar].survived, 0);
        assert_eq!(report.outcome, BattleOutcome::Draw);
        assert_eq!(report.loot, NO_LOOT);
        // Two deathstars: 30% of 10,000,000 metal and 8,000,000 crystal.
        assert_eq!(report.debris.metal, 3_000_000);
        assert_eq!(report.debris.crystal, 2_400_000);
    }
}

/// CMB-009: nobody left on either side is a draw, also with several fleets a
/// side. Nobody loots, and the debris of every fleet counts.
#[test]
fn mutual_destruction_in_a_joint_battle_is_a_draw() {
    let overwhelming = |units: &[(Unit, i64)]| Combatant {
        technology: CombatTechnology {
            weapons: 1_000,
            ..CombatTechnology::default()
        },
        ..fleet(units)
    };
    let joint = Battle {
        attackers: vec![
            overwhelming(&[(Unit::Battleship, 1)]),
            overwhelming(&[(Unit::Cruiser, 1)]),
        ],
        defenders: vec![
            overwhelming(&[(Unit::RocketLauncher, 1)]),
            overwhelming(&[(Unit::Battleship, 1)]),
        ],
        stock: battle(&[], &[]).stock,
    };
    let mut mutual = 0;
    for seed in 0..=255 {
        let report = resolve(&joint, seed);
        let left = |side: &[game_combat::CombatantReport]| -> i64 {
            side.iter()
                .flat_map(|fleet| fleet.units.values())
                .map(|unit| unit.survived)
                .sum()
        };
        if left(&report.attackers) + left(&report.defenders) > 0 {
            continue;
        }
        mutual += 1;
        assert_eq!(report.outcome, BattleOutcome::Draw, "seed {seed}");
        assert_eq!(report.loot, NO_LOOT);
        assert!(report.attackers.iter().all(|fleet| fleet.loot == NO_LOOT));
        // Two battleships and a cruiser; nothing from the launcher.
        let metal = 2 * 45_000 + 20_000;
        let crystal = 2 * 15_000 + 7_000;
        assert_eq!(report.debris.metal, metal * 3 / 10);
        assert_eq!(report.debris.crystal, crystal * 3 / 10);
    }
    assert!(
        mutual > 50,
        "only {mutual} battles ended in mutual destruction"
    );
}

/// CMB-005: 50 is below 1% of a large dome's 10,000, so nothing happens;
/// with weapons 10 it is exactly 1% and counts.
#[test]
fn shots_below_one_percent_of_the_shield_bounce() {
    let mut siege = battle(
        &[(Unit::LightFighter, 5_000)],
        &[(Unit::LargeShieldDome, 1)],
    );
    let report = resolve(&siege, 1);
    assert_eq!(report.outcome, BattleOutcome::Draw);
    assert_eq!(report.rounds.len(), 6);
    assert!(report.rounds.iter().all(|r| r.defenders.absorbed == 0));

    siege.attackers[0].technology.weapons = 10;
    let report = resolve(&siege, 1);
    assert_eq!(report.outcome, BattleOutcome::Attacker);
}

/// CMB-006 in the simplest measurable case. A light fighter (hull 400, shield
/// 10) hit once by a heavy fighter (150) keeps 260 of 400: 65%, so it explodes
/// with probability 35%. The formula used before gave 7%.
#[test]
fn explosion_chance_is_the_share_of_hull_lost() {
    let duel = battle(&[(Unit::HeavyFighter, 1)], &[(Unit::LightFighter, 1)]);
    let one_round = CombatRules {
        max_rounds: 1,
        ..CombatRules::default()
    };
    let runs = 20_000_u32;
    let mut exploded = 0;
    for run in 0..runs {
        let mut seed = [3; 32];
        seed[..4].copy_from_slice(&run.to_le_bytes());
        let report = resolve_battle(&duel, &one_round, &seed).unwrap();
        exploded += report.defenders[0].units[&Unit::LightFighter].lost;
    }
    let share = exploded as f64 / f64::from(runs);
    // Standard error 0.0034.
    assert!((share - 0.35).abs() < 0.015, "{share}");
}

/// CMB-002 and the empty cases around it.
#[test]
fn battles_without_an_opponent_end_at_once() {
    let raid = battle(&[(Unit::LargeCargo, 10)], &[]);
    let report = resolve(&raid, 1);
    assert_eq!(report.outcome, BattleOutcome::Attacker);
    assert!(report.rounds.is_empty());
    assert_eq!(
        report.loot.metal + report.loot.crystal + report.loot.deuterium,
        250_000
    );

    let nobody = resolve(&battle(&[], &[(Unit::LightLaser, 1)]), 1);
    assert_eq!(nobody.outcome, BattleOutcome::Defender);
    assert_eq!(nobody.loot.metal, 0);
}

/// CMB-010: 50% of the stock, and only into free space.
#[test]
fn loot_respects_the_share_and_the_free_hold() {
    let mut raid = battle(&[(Unit::LargeCargo, 100)], &[]);
    let loot = resolve(&raid, 1).loot;
    assert_eq!(
        (loot.metal, loot.crystal, loot.deuterium),
        (500_000, 300_000, 100_000)
    );

    raid.attackers[0].cargo_loaded = 2_500_000 - 9;
    let loot = resolve(&raid, 1).loot;
    assert_eq!(loot.metal + loot.crystal + loot.deuterium, 9);

    raid.attackers[0].cargo_loaded = 3_000_000;
    let loot = resolve(&raid, 1).loot;
    assert_eq!(loot.metal + loot.crystal + loot.deuterium, 0);
}

/// GAM-13: satellites fight, die and leave debris; defences leave none and
/// are partly rebuilt. Missiles stay out of it.
#[test]
fn satellites_and_defences_take_part() {
    let siege = battle(
        &[(Unit::Battleship, 20_000)],
        &[
            (Unit::SolarSatellite, 100),
            (Unit::RocketLauncher, 10_000),
            (Unit::InterplanetaryMissile, 5),
        ],
    );
    let report = resolve(&siege, 9);
    assert_eq!(report.outcome, BattleOutcome::Attacker);
    let units = &report.defenders[0].units;
    assert!(!units.contains_key(&Unit::InterplanetaryMissile));
    assert_eq!(units[&Unit::SolarSatellite].lost, 100);
    assert_eq!(units[&Unit::SolarSatellite].rebuilt, 0);
    let launchers = units[&Unit::RocketLauncher];
    assert_eq!(launchers.lost, 10_000);
    // CMB-011: 70%, standard deviation 46.
    assert!(
        (6_770..7_230).contains(&launchers.rebuilt),
        "{}",
        launchers.rebuilt
    );
    let lost = report.attackers[0].units[&Unit::Battleship].lost;
    assert_eq!(report.debris.metal, lost * 45_000 * 3 / 10);
    assert_eq!(
        report.debris.crystal,
        (lost * 15_000 + 100 * 2_000) * 3 / 10
    );
}

/// Each participant fights with their own technology and gets their own result.
#[test]
fn joint_battles_keep_participants_apart() {
    let strong = CombatTechnology {
        weapons: 0,
        shielding: 20,
        armour: 20,
    };
    let mut joint = Battle {
        attackers: vec![
            fleet(&[(Unit::Cruiser, 500)]),
            fleet(&[(Unit::Cruiser, 500)]),
        ],
        defenders: vec![
            fleet(&[(Unit::HeavyLaser, 300)]),
            fleet(&[(Unit::Battleship, 50)]),
        ],
        stock: PlanetStock {
            metal: 900_000,
            crystal: 0,
            deuterium: 0,
        },
    };
    joint.attackers[1].technology = strong;
    let report = resolve(&joint, 4);
    assert_eq!(report.outcome, BattleOutcome::Attacker);
    let weak = report.attackers[0].units[&Unit::Cruiser].lost;
    let tough = report.attackers[1].units[&Unit::Cruiser].lost;
    assert!(tough * 2 < weak, "{tough} against {weak}");
    // ACS-006: in proportion to free cargo.
    let parts: Vec<i64> = report.attackers.iter().map(|a| a.loot.metal).collect();
    assert_eq!(parts.iter().sum::<i64>(), report.loot.metal);
    assert_eq!(report.loot.metal, 450_000);
    let holds: Vec<i64> = report.attackers.iter().map(|a| a.cargo_capacity).collect();
    let fair = report.loot.metal * holds[0] / (holds[0] + holds[1]);
    assert!(
        (parts[0] - fair).abs() <= 1,
        "{parts:?} for holds {holds:?}"
    );
    assert_eq!(report.defenders.len(), 2);
}

/// CMB-021 and the other refusals.
#[test]
fn bad_input_is_an_error() {
    let names = |list: &[(&'static str, i64)]| {
        Combatant::from_names(CombatTechnology::default(), list.iter().copied(), 0)
    };
    assert_eq!(
        names(&[("frigate", 1)]),
        Err(CombatError::UnknownUnit("frigate".into()))
    );
    assert_eq!(
        names(&[("frigate", 0)]),
        Err(CombatError::UnknownUnit("frigate".into()))
    );
    assert_eq!(
        names(&[("cruiser", -1)]),
        Err(CombatError::NegativeCount("cruiser".into()))
    );
    let doubled = names(&[("smallCargo", 2), ("small_cargo", 3)]).unwrap();
    assert_eq!(doubled.units[&Unit::SmallCargo], 5);

    let refused =
        |battle: &Battle, rules: &CombatRules| resolve_battle(battle, rules, &[0; 32]).unwrap_err();
    let rules = CombatRules::default();
    assert_eq!(
        refused(&battle(&[(Unit::SolarSatellite, 1)], &[]), &rules),
        CombatError::CannotAttack(Unit::SolarSatellite)
    );
    assert_eq!(
        refused(&battle(&[(Unit::Cruiser, -1)], &[]), &rules),
        CombatError::NegativeCount("cruiser".into())
    );
    assert_eq!(
        refused(
            &battle(&[], &[(Unit::Cruiser, i64::MAX), (Unit::Bomber, 1)]),
            &rules
        ),
        CombatError::TooManyUnits
    );
    let mut odd = battle(&[(Unit::Cruiser, 1)], &[]);
    odd.stock.metal = -1;
    assert_eq!(refused(&odd, &rules), CombatError::InvalidStock);
    odd.stock.metal = 0;
    odd.attackers[0].cargo_loaded = -1;
    assert_eq!(refused(&odd, &rules), CombatError::InvalidCargo(-1));
    odd.attackers[0].cargo_loaded = 0;
    odd.attackers[0].technology.armour = -1;
    assert_eq!(refused(&odd, &rules), CombatError::InvalidTechnology(-1));
    odd.attackers[0].technology.armour = 0;
    for bad in [
        CombatRules {
            max_rounds: 0,
            ..rules.clone()
        },
        CombatRules {
            max_rounds: 21,
            ..rules.clone()
        },
        CombatRules {
            loot_share: 10_001,
            ..rules.clone()
        },
    ] {
        assert!(matches!(
            refused(&odd, &bad),
            CombatError::InvalidSetting(_)
        ));
    }
}

/// CMB-013. The expected text pins the exact numbers: any platform, compiler
/// or code change that alters a battle for a given seed fails here.
#[test]
fn a_seed_always_gives_the_same_report() {
    let fight = battle(
        &[
            (Unit::LightFighter, 300),
            (Unit::Cruiser, 40),
            (Unit::LargeCargo, 5),
        ],
        &[
            (Unit::HeavyFighter, 60),
            (Unit::RocketLauncher, 200),
            (Unit::SolarSatellite, 10),
        ],
    );
    let report = resolve(&fight, 42);
    let text = serde_json::to_string(&report).unwrap();
    assert_eq!(text, serde_json::to_string(&resolve(&fight, 42)).unwrap());
    assert_ne!(report, resolve(&fight, 43));
    assert_eq!(serde_json::from_str::<BattleReport>(&text).unwrap(), report);
    assert!(!text.contains("seed"));

    assert_eq!(
        summary(&report),
        "Attacker [(450, 270), (361, 153), (335, 58), (255, 5)] [4, 208, 40] [0, 0, 0] \
         Debris { metal: 192600, crystal: 107400 }"
    );
}

/// The same for a battle too large to track every unit.
#[test]
fn a_sampled_battle_is_just_as_repeatable() {
    let fight = battle(
        &[
            (Unit::LightFighter, 300_000_000),
            (Unit::Destroyer, 4_000_000),
            (Unit::Deathstar, 7),
        ],
        &[
            (Unit::Cruiser, 50_000_000),
            (Unit::LightLaser, 90_000_000),
            (Unit::PlasmaTurret, 3),
        ],
    );
    let report = resolve(&fight, 42);
    assert!(report.sampled);
    assert_eq!(
        summary(&report),
        "Draw [(309493401, 371443382), (126025092, 292256833), (21836786, 160651362), \
         (4928119, 67254985), (45255, 63063027), (688, 63025197)] [0, 0, 7] \
         [38773300, 24251234, 3] Debris { metal: 409360200000, crystal: 173576070000 }"
    );
}

/// Outcome, shots per round, survivors of both sides, debris.
fn summary(report: &BattleReport) -> String {
    let left = |side: &[game_combat::CombatantReport]| {
        side[0]
            .units
            .values()
            .map(|u| u.survived)
            .collect::<Vec<_>>()
    };
    let shots: Vec<_> = report
        .rounds
        .iter()
        .map(|r| (r.attackers.shots, r.defenders.shots))
        .collect();
    format!(
        "{:?} {:?} {:?} {:?} {:?}",
        report.outcome,
        shots,
        left(&report.attackers),
        left(&report.defenders),
        report.debris
    )
}

/// Every strength setting changes the battle, in the expected direction.
#[test]
fn strength_multipliers_decide_an_even_battle() {
    let even = battle(&[(Unit::Cruiser, 100)], &[(Unit::Cruiser, 100)]);
    let losses = |rules: &CombatRules| {
        (0..20)
            .map(|seed| {
                resolve_battle(&even, rules, &[seed; 32]).unwrap().attackers[0].units
                    [&Unit::Cruiser]
                    .lost
            })
            .sum::<i64>()
    };
    let one_round = CombatRules {
        max_rounds: 1,
        ..CombatRules::default()
    };
    let normal = losses(&one_round);
    let with = |change: fn(&mut CombatRules)| {
        let mut rules = one_round.clone();
        change(&mut rules);
        losses(&rules)
    };
    assert!(with(|rules| rules.weapon_multiplier_milli = 3_000) > normal);
    assert_eq!(with(|rules| rules.weapon_multiplier_milli = 0), 0);
    assert!(with(|rules| rules.shield_multiplier_milli = 10_000) < normal);
    assert!(with(|rules| rules.shield_multiplier_milli = 0) > normal);
    assert!(with(|rules| rules.hull_multiplier_milli = 10_000) < normal);
    assert!(with(|rules| rules.hull_multiplier_milli = 100) > normal);
}

#[test]
fn a_multiplier_outside_its_range_is_refused() {
    let fight = battle(&[(Unit::Cruiser, 1)], &[]);
    let rules = CombatRules::default();
    for bad in [
        CombatRules {
            hull_multiplier_milli: 99,
            ..rules.clone()
        },
        CombatRules {
            hull_multiplier_milli: 10_001,
            ..rules.clone()
        },
        CombatRules {
            weapon_multiplier_milli: 10_001,
            ..rules.clone()
        },
        CombatRules {
            shield_multiplier_milli: 10_001,
            ..rules.clone()
        },
    ] {
        assert!(matches!(
            resolve_battle(&fight, &bad, &[0; 32]),
            Err(CombatError::InvalidSetting(_))
        ));
    }
    for milli in [0, 100_001] {
        let mut fight = fight.clone();
        fight.attackers[0].cargo_multiplier_milli = milli;
        assert!(resolve_battle(&fight, &rules, &[0; 32]).is_err());
    }
    assert_eq!(game_combat::strength_multiplier_milli(1.5), Ok(1_500));
    for bad in [-0.1, 10.1, f64::NAN] {
        assert!(game_combat::strength_multiplier_milli(bad).is_err());
    }
}

/// CMB-010 with a larger or smaller hold: the loot fills it and no more.
#[test]
fn loot_respects_the_hold_a_fleet_was_launched_with() {
    for (milli, space) in [(500, 2_500), (1_000, 5_000), (3_000, 15_000)] {
        let mut raid = battle(&[(Unit::SmallCargo, 1)], &[]);
        raid.attackers[0].cargo_multiplier_milli = milli;
        raid.attackers[0].cargo_loaded = 100;
        let report = resolve(&raid, 1);
        assert_eq!(report.attackers[0].cargo_capacity, space);
        let loot = report.loot;
        assert_eq!(loot.metal + loot.crystal + loot.deuterium, space - 100);
    }
}

/// A stored battle replays exactly, and one stored without multipliers means
/// neutral ones.
#[test]
fn a_battle_and_its_rules_survive_storage() {
    let mut fight = battle(&[(Unit::Cruiser, 30)], &[(Unit::LightLaser, 80)]);
    fight.attackers[0].cargo_multiplier_milli = 2_000;
    let rules = CombatRules {
        hull_multiplier_milli: 1_300,
        ..CombatRules::default()
    };
    let stored = serde_json::to_value((&fight, &rules)).unwrap();
    let (again, same_rules): (Battle, CombatRules) = serde_json::from_value(stored).unwrap();
    assert_eq!(
        resolve_battle(&fight, &rules, &[9; 32]),
        resolve_battle(&again, &same_rules, &[9; 32])
    );
    let old: Combatant = serde_json::from_value(serde_json::json!({
        "technology": {"weapons": 0, "shielding": 0, "armour": 0}, "units": {}, "cargo_loaded": 0
    }))
    .unwrap();
    assert_eq!(old, Combatant::default());
}

/// PRM-004: 5% of the ships that a fleet loses come through, unless it is wiped
/// out. Defences with an officer hit and withstand more.
#[test]
fn officers_save_ships_and_strengthen_defences() {
    let plain = battle(&[(Unit::Cruiser, 5_000)], &[(Unit::RocketLauncher, 10_000)]);
    let mut led = plain.clone();
    led.attackers[0].ships_saved = 500;
    let mut defended = plain.clone();
    defended.defenders[0].defence_multiplier_milli = 1_100;
    let lost =
        |battle: &Battle, seed| resolve(battle, seed).attackers[0].units[&Unit::Cruiser].lost;
    let mut totals = [0, 0];
    for seed in 0..16 {
        let without = lost(&plain, seed);
        assert_eq!(lost(&led, seed), without - without / 20);
        totals[0] += without;
        totals[1] += lost(&defended, seed);
    }
    assert!(totals[1] > totals[0], "{totals:?}");

    let mut doomed = battle(&[(Unit::LightFighter, 10)], &[(Unit::Deathstar, 10)]);
    doomed.attackers[0].ships_saved = 500;
    assert_eq!(
        resolve(&doomed, 1).attackers[0].units[&Unit::LightFighter].survived,
        0
    );
}

#[test]
fn mining_support_is_vulnerable_but_cannot_join_a_raid() {
    let raid = battle(
        &[(Unit::Salvager, 1), (Unit::Surveyor, 1)],
        &[(Unit::Excavator, 1)],
    );
    let report = resolve(&raid, 3);
    let machines = report.defenders[0].units[&Unit::Excavator];
    assert_eq!((machines.lost, machines.rebuilt), (1, 0));
    assert_eq!((report.debris.metal, report.debris.crystal), (1_050, 450));
    assert_eq!(
        resolve_battle(
            &battle(&[(Unit::Excavator, 1)], &[]),
            &CombatRules::default(),
            &[0; 32]
        )
        .unwrap_err(),
        CombatError::CannotAttack(Unit::Excavator)
    );
}
