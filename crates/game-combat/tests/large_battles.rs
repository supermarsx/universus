//! CMB-015: time and memory of the largest battles.
//!
//! One test, because it measures the whole process. The limits are for debug
//! builds on a busy machine; the log has release figures. Run with
//! `cargo test --release -p game-combat --test large_battles -- --nocapture`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use game_combat::{resolve_battle, Battle, CombatRules, CombatTechnology, Combatant, PlanetStock};
use game_economy::Unit::{self, *};
use game_economy::UnitClass;

struct Counting;
static USED: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call is passed on to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let used = USED.fetch_add(layout.size(), Relaxed) + layout.size();
        PEAK.fetch_max(used, Relaxed);
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        USED.fetch_sub(layout.size(), Relaxed);
        System.dealloc(pointer, layout);
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn fleet(units: &[(Unit, i64)]) -> Combatant {
    Combatant {
        technology: CombatTechnology {
            weapons: 10,
            shielding: 10,
            armour: 10,
        },
        units: units.iter().copied().collect(),
        ..Combatant::default()
    }
}

/// Other weapon strengths than its allies, so no shots can be put together.
fn trained(weapons: i32, units: &[(Unit, i64)]) -> Combatant {
    let mut fleet = fleet(units);
    fleet.technology.weapons = weapons;
    fleet
}

fn all(class: UnitClass, count: i64) -> Vec<(Unit, i64)> {
    Unit::of_class(class)
        .filter(|unit| class != UnitClass::Ship || unit.spec().is_mobile())
        .map(|unit| (unit, count))
        .collect()
}

#[test]
fn large_battles_stay_far_inside_the_worker_lease() {
    let mixed = |scale: i64| {
        [
            (LightFighter, 30 * scale),
            (HeavyFighter, 6 * scale),
            (Cruiser, 6 * scale),
            (Battleship, 4 * scale),
            (Battlecruiser, 2 * scale),
            (Destroyer, scale),
            (LargeCargo, scale),
        ]
    };
    let everything: Vec<_> = all(UnitClass::Ship, 1_000_000_000);
    let walls: Vec<_> = all(UnitClass::Ship, 1_000_000_000)
        .into_iter()
        .chain(all(UnitClass::Defence, 1_000_000_000))
        .collect();
    // name, attackers, defenders, whether every unit must be tracked
    let battles = [
        (
            "one million ships",
            vec![fleet(&mixed(10_000))],
            vec![fleet(&mixed(10_000))],
            true,
        ),
        (
            "one million a side",
            vec![fleet(&mixed(20_000))],
            vec![fleet(&mixed(20_000))],
            true,
        ),
        (
            "a million deathstars, a million probes",
            vec![fleet(&[(Deathstar, 1_000_000)])],
            vec![fleet(&[(EspionageProbe, 1_000_000)])],
            false,
        ),
        (
            "slow attrition",
            vec![fleet(&[(EspionageProbe, 1_000_000_000)])],
            vec![fleet(&[
                (SolarSatellite, 1_000_000),
                (LightFighter, 1_000_000),
            ])],
            false,
        ),
        (
            "16 against 16, a billion of everything each",
            vec![fleet(&everything); 16],
            vec![fleet(&walls); 16],
            false,
        ),
        (
            "the same with 16 different technologies a side",
            (0..16).map(|level| trained(level, &everything)).collect(),
            (0..16).map(|level| trained(level, &walls)).collect(),
            false,
        ),
    ];
    for (name, attackers, defenders, exact) in battles {
        let battle = Battle {
            attackers,
            defenders,
            stock: PlanetStock::default(),
        };
        let before = USED.load(Relaxed);
        PEAK.store(before, Relaxed);
        let start = Instant::now();
        let report = resolve_battle(&battle, &CombatRules::default(), &[7; 32]).unwrap();
        let time = start.elapsed();
        let peak = (PEAK.load(Relaxed) - before) >> 20;
        println!(
            "{name}: {time:.2?}, {peak} MiB, {} rounds, {:?}, sampled {}",
            report.rounds.len(),
            report.outcome,
            report.sampled
        );
        assert!(!exact || !report.sampled, "{name} must not be sampled");
        assert!(peak <= 256, "{name}: {peak} MiB");
        let limit = if cfg!(debug_assertions) { 60 } else { 10 };
        assert!(time.as_secs() < limit, "{name}: {time:.2?}");
    }
}
