//! Expected figures come from the specification's text or are worked out in the
//! comments, never from the functions under test.

use std::collections::HashMap;

use game_economy::{Building, Cost, Requirement, Technology};
use game_moon::mechanics::{
    check_jump, deathstar_loss_percent, destroy_chance_percent, diameter_range, gate_wait_seconds,
    moon_chance_percent, moon_fields, next_moon_building, phalanx_covers, phalanx_reach,
    phalanx_sees, resolve_destruction, roll_moon, scan_wait_seconds, Gate, JumpError, LegEnd,
    MoonBuildError, MoonRules,
};

fn rules() -> MoonRules {
    MoonRules::default()
}

#[test]
fn moon_chance_follows_section_2() {
    let chance = |metal, crystal| moon_chance_percent(metal, crystal, &rules());
    assert_eq!(chance(50_000, 49_999), 0);
    assert_eq!(chance(50_000, 50_000), 1);
    assert_eq!(chance(1_000_000, 999_999), 19);
    assert_eq!(chance(1_000_000, 1_000_000), 20);
    assert_eq!(chance(i64::MAX, i64::MAX), 20);
    assert_eq!(chance(-5, 0), 0);
}

#[test]
fn diameters_follow_section_2_1() {
    // 2000 + 250 * 20 = 7000, give or take 200
    assert_eq!(diameter_range(20, &rules()), (6_800, 7_200));
    // 2000 + 250 = 2250, give or take 200
    assert_eq!(diameter_range(1, &rules()), (2_050, 2_450));
    // Below the minimum, clamped
    assert_eq!(diameter_range(0, &rules()), (2_000, 2_200));

    let sizes: Vec<i32> = (0..20_000)
        .filter_map(|seed| roll_moon(2_000_000, 0, seed, &rules()))
        .map(|moon| moon.diameter)
        .collect();
    assert_eq!(sizes.iter().min(), Some(&6_800));
    assert_eq!(sizes.iter().max(), Some(&7_200));
}

#[test]
fn moons_appear_as_often_as_the_chance_says() {
    let made = |metal| {
        (0..10_000)
            .filter(|seed| roll_moon(metal, 0, *seed, &rules()).is_some())
            .count()
    };
    assert_eq!(made(99_999), 0);
    assert!((800..=1_200).contains(&made(1_000_000)));
    assert!((1_800..=2_200).contains(&made(9_000_000)));
    // A repeated battle gives the same moon.
    for seed in 0..50 {
        assert_eq!(
            roll_moon(2_000_000, 0, seed, &rules()),
            roll_moon(2_000_000, 0, seed, &rules())
        );
    }
}

#[test]
fn a_new_moon_has_one_field_and_each_lunar_base_adds_two() {
    let fresh = moon_fields(0, 0, &rules());
    assert_eq!((fresh.total, fresh.free()), (1, 1));
    // 1 + 3 = 4 fields, one taken by the lunar base itself: 3 free, 2 more.
    let first = moon_fields(1, 1, &rules());
    assert_eq!((first.total, first.free()), (4, 3));
    assert_eq!(first.free() - fresh.free(), 2);
    // 1 + 30, ten of them taken by the lunar base
    let last = moon_fields(10, 10, &rules());
    assert_eq!((last.total, last.free()), (31, 21));
}

fn build(
    building: Building,
    levels: &[(Building, i32)],
    technology: i32,
) -> Result<(i32, Cost), MoonBuildError> {
    let levels: HashMap<Building, i32> = levels.iter().copied().collect();
    next_moon_building(
        building,
        |building| levels.get(&building).copied().unwrap_or(0),
        |_| technology,
        &rules(),
    )
}

#[test]
fn moon_buildings_follow_section_4() {
    // 20k / 40k / 0, doubling
    assert_eq!(
        build(Building::LunarBase, &[], 0),
        Ok((1, Cost::new(20_000, 40_000, 0)))
    );
    assert_eq!(
        build(Building::LunarBase, &[(Building::LunarBase, 2)], 0),
        Ok((3, Cost::new(80_000, 160_000, 0)))
    );
    let base = (Building::LunarBase, 1);
    assert_eq!(
        build(Building::SensorPhalanx, &[base], 8),
        Ok((1, Cost::new(20_000, 40_000, 20_000)))
    );
    assert_eq!(
        build(Building::SensorPhalanx, &[base], 7),
        Err(MoonBuildError::Missing(vec![Requirement::Technology(
            Technology::ComputerTechnology,
            8
        )]))
    );
    let gate = [(Building::LunarBase, 2), (Building::Shipyard, 1)];
    assert_eq!(
        build(Building::JumpGate, &gate, 7),
        Ok((1, Cost::new(2_000_000, 4_000_000, 2_000_000)))
    );
    assert!(matches!(
        build(Building::JumpGate, &[base], 7),
        Err(MoonBuildError::Missing(_))
    ));
}

#[test]
fn moons_refuse_silos_full_grids_and_an_eleventh_lunar_base() {
    for building in [Building::MissileSilo, Building::MetalMine] {
        assert_eq!(
            build(building, &[(Building::LunarBase, 1)], 20),
            Err(MoonBuildError::NotOnMoons(building))
        );
    }
    assert!(matches!(
        build(Building::LunarBase, &[(Building::RoboticsFactory, 1)], 0),
        Err(MoonBuildError::NoFreeField(_))
    ));
    assert_eq!(
        build(Building::LunarBase, &[(Building::LunarBase, 10)], 0),
        Err(MoonBuildError::MaxLevel(10))
    );
}

#[test]
fn phalanx_follows_sections_4_2_and_5() {
    // level^2 - 1
    assert_eq!(phalanx_reach(0), None);
    assert_eq!(phalanx_reach(1), Some(0));
    assert_eq!(phalanx_reach(3), Some(8));
    assert!(phalanx_covers(3, (1, 100), (1, 108)));
    assert!(phalanx_covers(3, (1, 100), (1, 92)));
    assert!(!phalanx_covers(3, (1, 100), (1, 109)));
    assert!(!phalanx_covers(3, (1, 100), (2, 100)));
    assert!(phalanx_covers(1, (1, 100), (1, 100)));
    // No phalanx sees nothing, not even its own system.
    assert!(!phalanx_covers(0, (1, 100), (1, 100)));

    assert!(phalanx_sees(LegEnd::Planet, LegEnd::Planet));
    assert!(!phalanx_sees(LegEnd::Moon, LegEnd::Planet));
    assert!(!phalanx_sees(LegEnd::Planet, LegEnd::Moon));
    assert!(!phalanx_sees(LegEnd::Moon, LegEnd::Other));

    assert_eq!(rules().scan_cost_deuterium, 5_000);
    assert_eq!(scan_wait_seconds(None, 100, &rules()), 0);
    assert_eq!(scan_wait_seconds(Some(100), 101, &rules()), 2);
    assert_eq!(scan_wait_seconds(Some(100), 103, &rules()), 0);
}

#[test]
fn jump_gate_follows_section_4_3() {
    let gate = |moon_id, last_used_at| Gate {
        moon_id,
        owner_id: 7,
        level: 1,
        last_used_at,
    };
    let jump = |from: &Gate, to: &Gate, ships: &[(&str, i64)]| {
        check_jump(from, to, ships.iter().copied(), 10_000, &rules())
    };
    let cargo = [("small_cargo", 5)];
    // Used 3,600 s ago is ready; 3,599 s ago is not.
    assert_eq!(jump(&gate(1, None), &gate(2, Some(6_400)), &cargo), Ok(()));
    assert_eq!(
        jump(&gate(1, None), &gate(2, Some(6_401)), &cargo),
        Err(JumpError::CoolingDown {
            moon_id: 2,
            seconds: 1
        })
    );
    // A gate used at the epoch is not "never used".
    assert_eq!(gate_wait_seconds(&gate(1, Some(0)), 600, &rules()), 3_000);
    assert_eq!(
        jump(&gate(1, None), &gate(1, None), &cargo),
        Err(JumpError::SameMoon)
    );
    let foreign = Gate {
        owner_id: 8,
        ..gate(2, None)
    };
    assert_eq!(
        jump(&gate(1, None), &foreign, &cargo),
        Err(JumpError::NotOwned)
    );
    let missing = Gate {
        level: 0,
        ..gate(2, None)
    };
    assert_eq!(
        jump(&gate(1, None), &missing, &cargo),
        Err(JumpError::NoGate { moon_id: 2 })
    );
    assert_eq!(
        jump(&gate(1, None), &gate(2, None), &[]),
        Err(JumpError::NoShips)
    );
    for bad in [
        ("solar_satellite", 1),
        ("rocket_launcher", 1),
        ("cruiser", 0),
        ("ufo", 1),
    ] {
        assert_eq!(
            jump(&gate(1, None), &gate(2, None), &[cargo[0], bad]),
            Err(JumpError::CannotJump(bad.0.to_string()))
        );
    }
}

fn close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 0.005, "{actual} != {expected}");
}

#[test]
fn destruction_chances_match_hand_calculation() {
    // sqrt(4000) = 63.2456
    close(destroy_chance_percent(1, 4_000, &rules()), 36.754);
    // (100 - 70.7107) * sqrt(5) = 29.2893 * 2.23607
    close(destroy_chance_percent(5, 5_000, &rules()), 65.493);
    // 36.754 * 3 = 110.3, capped
    assert_eq!(destroy_chance_percent(9, 4_000, &rules()), 100.0);
    // sqrt(12000) is above 100, so such a moon is safe
    assert_eq!(destroy_chance_percent(1_000, 12_000, &rules()), 0.0);
    assert_eq!(destroy_chance_percent(0, 4_000, &rules()), 0.0);
    // 63.2456 / 2, whatever the number of deathstars
    close(deathstar_loss_percent(4_000, &rules()), 31.623);
}

/// Specification section 15, and the plan's single-deathstar case.
#[test]
fn ten_thousand_attempts_land_within_two_points() {
    for (deathstars, diameter, destroy, loss) in
        [(1, 4_000, 36.754, 31.623), (5, 5_000, 65.493, 35.355)]
    {
        let (mut destroyed, mut failed, mut lost) = (0, 0, 0);
        for seed in 0..10_000 {
            let outcome = resolve_destruction(deathstars, diameter, seed, &rules());
            if outcome.moon_destroyed {
                destroyed += 1;
                assert_eq!(outcome.deathstars_lost, 0);
            } else {
                failed += 1;
                lost += outcome.deathstars_lost;
            }
        }
        let destroyed_percent = f64::from(destroyed) / 100.0;
        assert!(
            (destroyed_percent - destroy).abs() < 2.0,
            "{destroyed_percent}% destroyed, expected {destroy}%"
        );
        let lost_percent = 100.0 * lost as f64 / (f64::from(failed) * deathstars as f64);
        assert!(
            (lost_percent - loss).abs() < 2.0,
            "{lost_percent}% lost, expected {loss}%"
        );
    }
}

#[test]
fn losses_are_rolled_per_ship() {
    // Two deathstars against 8,000 km fail 85% of the time and must sometimes
    // lose exactly one of the pair.
    let losses: Vec<i64> = (0..1_000)
        .map(|seed| resolve_destruction(2, 8_000, seed, &rules()).deathstars_lost)
        .collect();
    for count in 0..=2 {
        assert!(losses.contains(&count), "never lost {count}");
    }
}

#[test]
fn huge_and_empty_fleets_are_handled() {
    // An indestructible moon: loss chance sqrt(10000) / 2 = 50%.
    let outcome = resolve_destruction(1_000_000_000, 10_000, 3, &rules());
    assert!(!outcome.moon_destroyed);
    // Six standard deviations of 15,811 around 500,000,000
    assert!((outcome.deathstars_lost - 500_000_000).abs() <= 94_900);

    let nobody = resolve_destruction(0, 4_000, 3, &rules());
    assert!(!nobody.moon_destroyed);
    assert_eq!(nobody.deathstars_lost, 0);
}

#[test]
fn settings_can_be_given_in_part() {
    let rules: MoonRules = serde_json::from_str(r#"{"chanceCapPercent": 30}"#).unwrap();
    assert_eq!(rules.chance_cap_percent, 30);
    assert_eq!(rules.max_lunar_base, 10);
    assert_eq!(moon_chance_percent(5_000_000, 0, &rules), 30);
}
