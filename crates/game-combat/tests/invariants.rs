//! Properties every battle must have, checked on thousands of random ones.
//!
//! The cases come from a fixed generator, so a failure names a case that can
//! be run again.

use std::collections::BTreeMap;

use game_combat::{
    resolve_battle, Battle, BattleOutcome, BattleReport, CombatRules, CombatTechnology, Combatant,
    PlanetStock, SideRound,
};
use game_economy::{Unit, UnitClass};

struct Cases(u64);

impl Cases {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) % bound
    }

    /// Mostly small, sometimes huge.
    fn count(&mut self) -> i64 {
        let ceiling = [2, 10, 100, 1_000, 3_000, 10_000_000_000][self.below(6) as usize];
        // Huge numbers are rare, because debug builds are slow.
        let ceiling = if ceiling > 3_000 && self.below(40) > 0 {
            50
        } else {
            ceiling
        };
        self.below(ceiling) as i64
    }

    fn combatant(&mut self, attacking: bool) -> Combatant {
        let mut units = BTreeMap::new();
        for _ in 0..self.below(6) {
            let unit = Unit::ALL[self.below(Unit::ALL.len() as u64) as usize];
            if !attacking || unit.spec().is_mobile() {
                units.insert(unit, self.count());
            }
        }
        Combatant {
            technology: CombatTechnology {
                weapons: self.below(20) as i32,
                shielding: self.below(20) as i32,
                armour: self.below(20) as i32,
            },
            units,
            cargo_loaded: self.below(100_000) as i64,
            cargo_multiplier_milli: 1_000,
            ..Combatant::default()
        }
    }

    fn battle(&mut self) -> Battle {
        let attackers = 1 + self.below(4);
        let defenders = 1 + self.below(4);
        Battle {
            attackers: (0..attackers).map(|_| self.combatant(true)).collect(),
            defenders: (0..defenders).map(|_| self.combatant(false)).collect(),
            stock: PlanetStock {
                metal: self.below(10_000_000) as i64,
                crystal: self.below(1_000_000) as i64,
                deuterium: self.below(3) as i64,
            },
        }
    }

    fn rules(&mut self) -> CombatRules {
        CombatRules {
            max_rounds: 1 + self.below(8) as u32,
            rapid_fire: self.below(5) > 0,
            loot_share: self.below(10_001) as u32,
            debris_metal_share: self.below(10_001) as u32,
            debris_crystal_share: self.below(10_001) as u32,
            defence_rebuild_chance: self.below(10_001) as u32,
            ..CombatRules::default()
        }
    }
}

fn check_side(
    input: &[Combatant],
    reports: &[game_combat::CombatantReport],
    rounds: &[&SideRound],
    rebuilds: bool,
) {
    assert_eq!(input.len(), reports.len());
    for (index, (combatant, report)) in input.iter().zip(reports).enumerate() {
        assert_eq!(combatant.technology, report.technology);
        let mut hold = 0;
        for (&unit, &start) in &combatant.units {
            if start == 0 || unit.class() == UnitClass::Missile {
                assert!(!report.units.contains_key(&unit));
                continue;
            }
            let outcome = report.units[&unit];
            assert_eq!(outcome.start, start);
            assert_eq!(outcome.lost, outcome.start - outcome.survived);
            assert!(outcome.lost >= 0 && outcome.survived >= 0);
            assert!((0..=outcome.lost).contains(&outcome.rebuilt));
            if !rebuilds || unit.class() != UnitClass::Defence {
                assert_eq!(outcome.rebuilt, 0);
            }
            hold += outcome.survived * unit.spec().cargo;

            // Counts only ever fall, from the start to the survivors.
            let mut previous = start;
            for (number, round) in rounds.iter().enumerate() {
                let now = round.forces[index].get(&unit).copied().unwrap_or(0);
                assert!(now >= 0 && now <= previous);
                assert!(number > 0 || now == start);
                previous = now;
            }
            assert!(outcome.survived <= previous);
        }
        assert_eq!(report.cargo_capacity, hold);
    }
    let lost: i64 = reports
        .iter()
        .flat_map(|r| r.units.values())
        .map(|u| u.lost)
        .sum();
    assert_eq!(lost, rounds.iter().map(|round| round.lost).sum::<i64>());
    for round in rounds {
        let standing: i64 = round.forces.iter().flat_map(|f| f.values()).sum();
        assert!(round.shots >= standing, "every unit fires at least once");
        assert!(round.firepower >= 0 && round.absorbed >= 0);
    }
}

fn check(battle: &Battle, rules: &CombatRules, report: &BattleReport) {
    let attacking: Vec<_> = report.rounds.iter().map(|r| &r.attackers).collect();
    let defending: Vec<_> = report.rounds.iter().map(|r| &r.defenders).collect();
    check_side(&battle.attackers, &report.attackers, &attacking, false);
    check_side(&battle.defenders, &report.defenders, &defending, true);
    assert!(report.rounds.len() <= rules.max_rounds as usize);

    let left = |side: &[game_combat::CombatantReport]| -> i64 {
        side.iter()
            .flat_map(|r| r.units.values())
            .map(|u| u.survived)
            .sum()
    };
    let expected = match (left(&report.attackers), left(&report.defenders)) {
        (0, 0) if !report.rounds.is_empty() => BattleOutcome::Draw,
        (0, _) => BattleOutcome::Defender,
        (_, 0) => BattleOutcome::Attacker,
        _ => BattleOutcome::Draw,
    };
    assert_eq!(report.outcome, expected);
    if expected == BattleOutcome::Draw && left(&report.attackers) > 0 {
        assert_eq!(report.rounds.len(), rules.max_rounds as usize);
    }

    // Loot: within the share, within each hold, adds up, winners only.
    let share = |stock: i64| (i128::from(stock) * i128::from(rules.loot_share) / 10_000) as i64;
    let limits = [
        (report.loot.metal, share(battle.stock.metal)),
        (report.loot.crystal, share(battle.stock.crystal)),
        (report.loot.deuterium, share(battle.stock.deuterium)),
    ];
    for (taken, limit) in limits {
        assert!((0..=limit).contains(&taken));
    }
    let mut parts = [0; 3];
    let mut room = 0;
    for (combatant, attacker) in battle.attackers.iter().zip(&report.attackers) {
        let loot = &attacker.loot;
        let free = (attacker.cargo_capacity - combatant.cargo_loaded).max(0);
        assert!(loot.metal >= 0 && loot.crystal >= 0 && loot.deuterium >= 0);
        assert!(loot.metal + loot.crystal + loot.deuterium <= free);
        parts[0] += loot.metal;
        parts[1] += loot.crystal;
        parts[2] += loot.deuterium;
        room += free;
    }
    assert_eq!(
        parts,
        [
            report.loot.metal,
            report.loot.crystal,
            report.loot.deuterium
        ]
    );
    let total: i64 = parts.iter().sum();
    let available: i64 = limits.iter().map(|(_, limit)| limit).sum();
    match report.outcome {
        BattleOutcome::Attacker => assert_eq!(total, available.min(room)),
        _ => assert_eq!(total, 0),
    }
    for defender in &report.defenders {
        assert_eq!(
            defender.loot.metal + defender.loot.crystal + defender.loot.deuterium,
            0
        );
    }

    // Debris: exactly the share of the ships lost, nothing from defences.
    let ships = Unit::of_class(UnitClass::Ship).map(|unit| {
        let lost: i64 = report
            .attackers
            .iter()
            .chain(&report.defenders)
            .filter_map(|r| r.units.get(&unit))
            .map(|u| u.lost)
            .sum();
        let cost = unit.spec().cost;
        (
            i128::from(lost) * i128::from(cost.metal),
            i128::from(lost) * i128::from(cost.crystal),
        )
    });
    let (metal, crystal) = ships.fold((0, 0), |sum, ship| (sum.0 + ship.0, sum.1 + ship.1));
    let part = |price: i128, share: u32| price * i128::from(share) / 10_000;
    assert_eq!(
        i128::from(report.debris.metal),
        part(metal, rules.debris_metal_share)
    );
    assert_eq!(
        i128::from(report.debris.crystal),
        part(crystal, rules.debris_crystal_share)
    );
}

#[test]
fn every_battle_keeps_the_books_balanced() {
    let mut outcomes = BTreeMap::new();
    let mut sampled = 0;
    for case in 0..3_000_u64 {
        let mut cases = Cases(case * 1_000_003);
        let battle = cases.battle();
        let rules = cases.rules();
        let mut seed = [0; 32];
        seed[..8].copy_from_slice(&case.to_le_bytes());
        let report = resolve_battle(&battle, &rules, &seed)
            .unwrap_or_else(|error| panic!("case {case}: {error}"));
        println!("case {case}");
        check(&battle, &rules, &report);
        assert_eq!(report, resolve_battle(&battle, &rules, &seed).unwrap());
        *outcomes.entry(format!("{:?}", report.outcome)).or_insert(0) += 1;
        sampled += u32::from(report.sampled);
    }
    println!("{outcomes:?}, {sampled} sampled");
    // The generator must reach every kind of battle, or this proves little.
    assert!(
        outcomes.len() == 3 && outcomes.values().all(|count| *count > 100),
        "{outcomes:?}"
    );
    assert!(sampled > 20, "{sampled}");
}
