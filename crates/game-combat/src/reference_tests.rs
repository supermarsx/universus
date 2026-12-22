//! Compares the engine with a plain simulation that fires one unit at a time.
//!
//! The reference shares nothing with the engine but the unit table: it uses
//! floating point, its own random generator, one struct per ship and the rules
//! in the order the specification states them. For each scenario both run on
//! many seeds, and the averages and second moments (hence the spread) of every
//! survivor count, shot count and winner must agree within statistical error.

use std::collections::BTreeMap;

use game_economy::Unit;

use crate::battle::{resolve_with_limits, Battle, BattleOutcome, CombatRules, Combatant};
use crate::engine::Limits;
use crate::{CombatTechnology, PlanetStock};

struct SplitMix(u64);

impl SplitMix {
    fn unit_interval(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
    }
}

struct Ship {
    owner: usize,
    unit: Unit,
    weapon: f64,
    full_shield: f64,
    shield: f64,
    full_hull: f64,
    hull: f64,
    exploded: bool,
}

fn launch(side: &[Combatant]) -> Vec<Ship> {
    let mut ships = Vec::new();
    for (owner, combatant) in side.iter().enumerate() {
        for (&unit, &count) in &combatant.units {
            let spec = unit.spec();
            let bonus = |level: i32| 1.0 + 0.1 * f64::from(level);
            let shield = spec.shield * bonus(combatant.technology.shielding);
            let hull = spec.structure as f64 / 10.0 * bonus(combatant.technology.armour);
            for _ in 0..count {
                ships.push(Ship {
                    owner,
                    unit,
                    weapon: spec.weapon * bonus(combatant.technology.weapons),
                    full_shield: shield,
                    shield,
                    full_hull: hull,
                    hull,
                    exploded: false,
                });
            }
        }
    }
    ships
}

/// One side fires at the other; returns the number of shots. Who hits whom is
/// settled first, since a destroyed unit draws fire until the round ends. Then
/// the shots land in shuffled order.
fn volley(shooters: &[Ship], targets: &mut [Ship], rapid_fire: bool, random: &mut SplitMix) -> u64 {
    let mut shots = Vec::new();
    for shooter in shooters {
        loop {
            let index = (random.unit_interval() * targets.len() as f64) as usize;
            shots.push((shooter.weapon, index));
            let again = f64::from(shooter.unit.spec().rapid_fire_against(targets[index].unit));
            if !rapid_fire || random.unit_interval() >= (again - 1.0) / again {
                break;
            }
        }
    }
    for last in (1..shots.len()).rev() {
        let other = (random.unit_interval() * (last + 1) as f64) as usize;
        shots.swap(last, other);
    }
    for (weapon, index) in &shots {
        let target = &mut targets[*index];
        // The tolerance keeps "exactly 1%" from bouncing on rounding noise.
        if !target.exploded && *weapon >= target.full_shield * 0.01 * (1.0 - 1e-9) {
            let blocked = weapon.min(target.shield);
            target.shield -= blocked;
            target.hull -= weapon - blocked;
            if target.hull <= 1e-9 {
                target.exploded = true;
            } else if target.hull < target.full_hull * 0.7 * (1.0 - 1e-12) {
                let chance = 1.0 - target.hull / target.full_hull;
                target.exploded = random.unit_interval() < chance;
            }
        }
    }
    shots.len() as u64
}

/// Named numbers describing how one battle went.
type Observation = BTreeMap<String, f64>;

fn key(side: &str, owner: usize, unit: Unit) -> String {
    format!("{side} {owner} {unit} left")
}

fn reference(battle: &Battle, rules: &CombatRules, seed: u64) -> Observation {
    let mut random = SplitMix(seed.wrapping_mul(0x5851_f42d_4c95_7f2d));
    let mut sides = [launch(&battle.attackers), launch(&battle.defenders)];
    let mut shots = [0, 0];
    let mut rounds = 0;
    while rounds < rules.max_rounds && sides.iter().all(|side| !side.is_empty()) {
        rounds += 1;
        // Nothing is removed until both sides have fired.
        let [attackers, defenders] = &mut sides;
        shots[0] += volley(attackers, defenders, rules.rapid_fire, &mut random);
        shots[1] += volley(defenders, attackers, rules.rapid_fire, &mut random);
        for side in &mut sides {
            side.retain(|ship| !ship.exploded);
            for ship in side {
                ship.shield = ship.full_shield;
            }
        }
    }
    let mut seen = Observation::new();
    for ((name, start), left) in [
        ("attacker", &battle.attackers),
        ("defender", &battle.defenders),
    ]
    .into_iter()
    .zip(&sides)
    {
        for (owner, combatant) in start.iter().enumerate() {
            for unit in combatant.units.keys() {
                seen.insert(key(name, owner, *unit), 0.0);
            }
        }
        for ship in left {
            *seen.get_mut(&key(name, ship.owner, ship.unit)).unwrap() += 1.0;
        }
    }
    let won = !sides[0].is_empty() && sides[1].is_empty();
    let drawn = !sides[0].is_empty() && !sides[1].is_empty();
    seen.insert("attacker won".into(), f64::from(u8::from(won)));
    seen.insert("draw".into(), f64::from(u8::from(drawn)));
    seen.insert("rounds".into(), f64::from(rounds));
    seen.insert("attacker shots".into(), shots[0] as f64);
    seen.insert("defender shots".into(), shots[1] as f64);
    seen
}

fn engine(battle: &Battle, rules: &CombatRules, seed: u64, limits: &Limits) -> (Observation, bool) {
    let mut bytes = [0x5a; 32];
    bytes[..8].copy_from_slice(&seed.to_le_bytes());
    let report = resolve_with_limits(battle, rules, &bytes, limits).unwrap();
    let mut seen = Observation::new();
    for (name, side) in [
        ("attacker", &report.attackers),
        ("defender", &report.defenders),
    ] {
        for (owner, combatant) in side.iter().enumerate() {
            for (unit, outcome) in &combatant.units {
                seen.insert(key(name, owner, *unit), outcome.survived as f64);
            }
        }
    }
    let is = |outcome| f64::from(u8::from(report.outcome == outcome));
    seen.insert("attacker won".into(), is(BattleOutcome::Attacker));
    seen.insert("draw".into(), is(BattleOutcome::Draw));
    seen.insert("rounds".into(), report.rounds.len() as f64);
    let shots =
        |pick: fn(&crate::BattleRound) -> i64| report.rounds.iter().map(pick).sum::<i64>() as f64;
    seen.insert(
        "attacker shots".into(),
        shots(|round| round.attackers.shots),
    );
    seen.insert(
        "defender shots".into(),
        shots(|round| round.defenders.shots),
    );
    (seen, report.sampled)
}

/// Mean and squared standard error of `value^power`.
fn moment(samples: &[Observation], name: &str, power: i32) -> (f64, f64) {
    let n = samples.len() as f64;
    let values: Vec<f64> = samples.iter().map(|s| s[name].powi(power)).collect();
    let mean = values.iter().sum::<f64>() / n;
    let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1.0);
    (mean, variance / n)
}

fn fleet(technology: (i32, i32, i32), units: &[(Unit, i64)]) -> Combatant {
    Combatant {
        technology: CombatTechnology {
            weapons: technology.0,
            shielding: technology.1,
            armour: technology.2,
        },
        units: units.iter().copied().collect(),
        ..Combatant::default()
    }
}

fn battle(attackers: Vec<Combatant>, defenders: Vec<Combatant>) -> Battle {
    Battle {
        attackers,
        defenders,
        stock: PlanetStock::default(),
    }
}

/// Decided by which shots meet the fresh shields. With units firing in table
/// order the defender won 6.5% of these battles.
fn close_battle() -> Battle {
    use Unit::*;
    battle(
        vec![fleet((5, 5, 5), &[(Battleship, 20), (SmallCargo, 10)])],
        vec![fleet(
            (4, 4, 4),
            &[(HeavyFighter, 80), (GaussCannon, 5), (IonCannon, 10)],
        )],
    )
}

fn scenarios() -> Vec<(&'static str, Battle, CombatRules)> {
    use Unit::*;
    let rules = CombatRules::default();
    let mixed = battle(
        vec![fleet(
            (2, 1, 3),
            &[
                (LightFighter, 60),
                (Cruiser, 14),
                (Battleship, 4),
                (SmallCargo, 10),
            ],
        )],
        vec![fleet(
            (1, 2, 0),
            &[
                (LightFighter, 40),
                (HeavyFighter, 12),
                (SolarSatellite, 20),
                (RocketLauncher, 50),
                (GaussCannon, 1),
                (SmallShieldDome, 1),
            ],
        )],
    );
    vec![
        ("rapid fire and defences", mixed.clone(), rules.clone()),
        (
            "no rapid fire",
            mixed,
            CombatRules {
                rapid_fire: false,
                ..rules.clone()
            },
        ),
        (
            "joint attack on a held planet",
            battle(
                vec![
                    fleet((5, 0, 2), &[(Cruiser, 12), (LightFighter, 25)]),
                    fleet((0, 4, 0), &[(Battlecruiser, 6), (LargeCargo, 8)]),
                    fleet((1, 1, 1), &[(Destroyer, 2), (Bomber, 2)]),
                ],
                vec![
                    fleet((3, 3, 3), &[(HeavyLaser, 12), (IonCannon, 5), (Cruiser, 6)]),
                    fleet((0, 0, 7), &[(Battleship, 6), (LightFighter, 30)]),
                ],
            ),
            rules.clone(),
        ),
        (
            "deathstar against a swarm",
            battle(
                vec![fleet((0, 0, 0), &[(Deathstar, 1)])],
                vec![fleet(
                    (0, 0, 0),
                    &[(LightFighter, 500), (Destroyer, 6), (PlasmaTurret, 4)],
                )],
            ),
            rules.clone(),
        ),
        ("close battle", close_battle(), rules.clone()),
        (
            "weak weapons, bounces and slow attrition",
            battle(
                vec![fleet(
                    (0, 0, 0),
                    &[(EspionageProbe, 30), (Recycler, 40), (LightFighter, 60)],
                )],
                vec![fleet(
                    (0, 0, 0),
                    &[(SolarSatellite, 15), (LargeShieldDome, 1), (ColonyShip, 6)],
                )],
            ),
            rules,
        ),
    ]
}

#[test]
fn engine_matches_one_unit_at_a_time() {
    const SEEDS: u64 = 3_000;
    let mut worst = 0.0_f64;
    let mut compared = 0;
    let mut failures = Vec::new();
    for (scenario, battle, rules) in scenarios() {
        let plain: Vec<_> = (0..SEEDS).map(|s| reference(&battle, &rules, s)).collect();
        let grouped: Vec<_> = (0..SEEDS)
            .map(|s| engine(&battle, &rules, s, &Limits::default()))
            .inspect(|(_, sampled)| assert!(!sampled))
            .map(|(seen, _)| seen)
            .collect();
        for name in plain[0].keys() {
            for power in [1, 2] {
                let (expected, error) = moment(&plain, name, power);
                let (actual, other_error) = moment(&grouped, name, power);
                let spread = (error + other_error).sqrt();
                if spread == 0.0 {
                    assert_eq!(expected, actual, "{scenario}: {name}^{power}");
                    continue;
                }
                let z = (actual - expected) / spread;
                println!("{scenario}: {name}^{power}: {expected:.3} vs {actual:.3}, z {z:.2}");
                worst = worst.max(z.abs());
                compared += 1;
                if z.abs() >= 4.5 {
                    failures.push(format!("{scenario}: {name}^{power}: z {z:.2}"));
                }
            }
        }
    }
    println!("{compared} comparisons, largest |z| {worst:.2}");
    assert!(compared > 50);
    // About 1 in 150,000 per comparison if the two agree.
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A third simulation, written by the verifier in another language, gives the
/// defender 12.2% of these battles.
#[test]
fn a_close_battle_does_not_depend_on_the_table_order() {
    const SEEDS: u64 = 6_000;
    let won = (0..SEEDS)
        .filter(|seed| {
            let mut bytes = [0x33; 32];
            bytes[..8].copy_from_slice(&seed.to_le_bytes());
            let report = resolve_with_limits(
                &close_battle(),
                &CombatRules::default(),
                &bytes,
                &Limits::default(),
            );
            report.unwrap().outcome == BattleOutcome::Defender
        })
        .count();
    let share = won as f64 / SEEDS as f64;
    println!("the defender wins {:.1}%", share * 100.0);
    assert!((0.10..0.145).contains(&share), "{share}");
}

/// The sampling used for very large sides, forced here by a small limit on
/// battles the reference can still run.
#[test]
fn sampling_matches_one_unit_at_a_time() {
    const SEEDS: u64 = 200;
    let limits = Limits {
        tracked_units: 1_500,
        applied_shots: 3_000,
    };
    for (scenario, mut battle, rules) in scenarios() {
        for combatant in battle.attackers.iter_mut().chain(&mut battle.defenders) {
            for count in combatant.units.values_mut() {
                *count *= 50;
            }
        }
        let plain: Vec<_> = (0..SEEDS).map(|s| reference(&battle, &rules, s)).collect();
        let sampled: Vec<_> = (0..SEEDS)
            .map(|s| engine(&battle, &rules, s, &limits))
            .inspect(|(_, sampled)| assert!(sampled, "{scenario} was not sampled"))
            .map(|(seen, _)| seen)
            .collect();
        let mut start = BTreeMap::new();
        for (name, side) in [
            ("attacker", &battle.attackers),
            ("defender", &battle.defenders),
        ] {
            for (owner, combatant) in side.iter().enumerate() {
                for (unit, count) in &combatant.units {
                    start.insert(key(name, owner, *unit), *count as f64);
                }
            }
        }
        for name in plain[0].keys() {
            let (expected, error) = moment(&plain, name, 1);
            let (actual, other_error) = moment(&sampled, name, 1);
            let scale = match start.get(name) {
                Some(count) => *count,
                None if name.ends_with("shots") => expected,
                None => 1.0,
            };
            let gap = (actual - expected).abs() / scale;
            println!(
                "{scenario}: {name}: {expected:.2} vs {actual:.2}, gap {:.3}%",
                gap * 100.0
            );
            let allowed = 0.015 + 4.5 * (error + other_error).sqrt() / scale;
            assert!(gap < allowed, "{scenario}: {name}: {expected} vs {actual}");
        }
    }
}

/// The same comparison with some 200,000 units, all tracked. This reaches the
/// normal distribution used for large shot counts.
#[test]
fn large_battles_match_one_unit_at_a_time() {
    const SEEDS: u64 = 40;
    for index in [0, 2] {
        let (scenario, mut battle, rules) = scenarios().swap_remove(index);
        for combatant in battle.attackers.iter_mut().chain(&mut battle.defenders) {
            for count in combatant.units.values_mut() {
                *count *= 1_000;
            }
        }
        let plain: Vec<_> = (0..SEEDS).map(|s| reference(&battle, &rules, s)).collect();
        let grouped: Vec<_> = (0..SEEDS)
            .map(|s| engine(&battle, &rules, s, &Limits::default()))
            .inspect(|(_, sampled)| assert!(!sampled))
            .map(|(seen, _)| seen)
            .collect();
        for name in plain[0].keys() {
            let (expected, error) = moment(&plain, name, 1);
            let (actual, other_error) = moment(&grouped, name, 1);
            let spread = (error + other_error).sqrt();
            println!("{scenario}: {name}: {expected:.1} vs {actual:.1}, error {spread:.2}");
            // Rare survivors are not normally distributed, hence the extra 1.
            assert!(
                (actual - expected).abs() <= 5.0 * spread + 1.0,
                "{scenario}: {name}: {expected} vs {actual}, error {spread}"
            );
        }
    }
}
