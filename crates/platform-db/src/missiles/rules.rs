//! Range, flight time and damage of interplanetary missiles.
//!
//! The specification gives no numbers (SHP-008), so these are the classic rules
//! of the genre. Values of units come from the rules crate, and range and speed
//! from the settings.

use std::collections::BTreeMap;

use game_economy::{Unit, UnitClass};
use game_fleet::MovementSettings;

use crate::MissileSettings;

/// Systems a missile can cross. `None` if it cannot fly at all.
pub(super) fn range_in_systems(impulse_drive: i32, settings: &MissileSettings) -> Option<i64> {
    let range =
        i64::from(impulse_drive.max(0)) * settings.range_per_drive_level - settings.range_reduction;
    (impulse_drive > 0 && range >= 0).then_some(range)
}

/// Faster in faster universes, as flights are (FLT-007).
pub(super) fn flight_seconds(
    systems: i64,
    settings: &MissileSettings,
    movement: &MovementSettings,
) -> i64 {
    let seconds = i128::from(settings.flight_base_seconds)
        + i128::from(settings.flight_seconds_per_system) * i128::from(systems);
    let speed_milli = (i128::from(movement.planning.universe_speed)
        * i128::from(movement.fleet_speed_multiplier_milli))
    .max(1);
    let rounded = (seconds * 1_000 + speed_milli / 2) / speed_milli;
    i64::try_from(rounded).unwrap_or(i64::MAX).max(1)
}

/// The missiles that got through, and what makes them and their targets strong.
#[derive(Debug, Clone, Copy)]
pub(super) struct Strike {
    pub(super) hits: i64,
    pub(super) weapons_technology: i32,
    pub(super) armour_technology: i32,
    pub(super) damage_multiplier_milli: u32,
    pub(super) hull_multiplier_milli: u32,
}

/// Defences destroyed by a strike. The power of all hits is spent on the
/// primary target first, then on the other kinds in the order of the unit
/// table. A unit falls when the power left covers its hull; shields, domes
/// included, do not help. Power that is not enough for one more unit of a kind
/// goes on to the next kind.
pub(super) fn destroyed_defences(
    strike: &Strike,
    standing: &BTreeMap<Unit, i64>,
    primary: Option<Unit>,
) -> BTreeMap<Unit, i64> {
    // Both sides are in the same small fraction of a point, which keeps the
    // tenths of technology levels and hulls and the thousandths of the
    // settings exact.
    let mut power = i128::from(strike.hits.max(0))
        * Unit::InterplanetaryMissile.spec().weapon.round() as i128
        * i128::from(10 + strike.weapons_technology.max(0))
        * i128::from(strike.damage_multiplier_milli)
        * 10;
    let mut destroyed = BTreeMap::new();
    let others = Unit::of_class(UnitClass::Defence).filter(|unit| Some(*unit) != primary);
    for unit in primary.into_iter().chain(others) {
        let count = i128::from(standing.get(&unit).copied().unwrap_or(0).max(0));
        let hull = (i128::from(unit.spec().structure)
            * i128::from(10 + strike.armour_technology.max(0))
            * i128::from(strike.hull_multiplier_milli))
        .max(1);
        let fallen = (power / hull).min(count);
        if fallen > 0 {
            power -= fallen * hull;
            destroyed.insert(unit, fallen as i64);
        }
    }
    destroyed
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: MissileSettings = MissileSettings {
        range_per_drive_level: 5,
        range_reduction: 1,
        flight_base_seconds: 30,
        flight_seconds_per_system: 60,
    };

    fn strike(hits: i64) -> Strike {
        Strike {
            hits,
            weapons_technology: 0,
            armour_technology: 0,
            damage_multiplier_milli: 1_000,
            hull_multiplier_milli: 1_000,
        }
    }

    /// How many units one missile destroys without technology.
    fn per_missile(unit: Unit) -> i64 {
        (Unit::InterplanetaryMissile.spec().weapon / unit.spec().hull()) as i64
    }

    #[test]
    fn range_grows_with_the_drive() {
        assert_eq!(range_in_systems(0, &SETTINGS), None);
        assert_eq!(range_in_systems(1, &SETTINGS), Some(4));
        assert_eq!(range_in_systems(6, &SETTINGS), Some(29));
        let short = MissileSettings {
            range_reduction: 11,
            ..SETTINGS
        };
        assert_eq!(range_in_systems(2, &short), None);
    }

    #[test]
    fn flights_are_faster_in_faster_universes() {
        let mut movement = MovementSettings::default();
        movement.planning.universe_speed = 1;
        movement.fleet_speed_multiplier_milli = 1_000;
        assert_eq!(flight_seconds(0, &SETTINGS, &movement), 30);
        assert_eq!(flight_seconds(4, &SETTINGS, &movement), 270);
        movement.planning.universe_speed = 2;
        movement.fleet_speed_multiplier_milli = 1_500;
        assert_eq!(flight_seconds(4, &SETTINGS, &movement), 90);
        movement.planning.universe_speed = 1_000;
        assert_eq!(flight_seconds(0, &SETTINGS, &movement), 1);
    }

    #[test]
    fn power_goes_to_the_primary_target_and_then_on() {
        let standing = BTreeMap::from([
            (Unit::RocketLauncher, 1_000),
            (Unit::GaussCannon, 2),
            (Unit::PlasmaTurret, 1),
        ]);
        let without = destroyed_defences(&strike(1), &standing, None);
        assert_eq!(
            without,
            BTreeMap::from([(Unit::RocketLauncher, per_missile(Unit::RocketLauncher))])
        );
        let at_gauss = destroyed_defences(&strike(1), &standing, Some(Unit::GaussCannon));
        assert_eq!(at_gauss[&Unit::GaussCannon], 2);
        let left =
            Unit::InterplanetaryMissile.spec().weapon - 2.0 * Unit::GaussCannon.spec().hull();
        assert_eq!(
            at_gauss[&Unit::RocketLauncher],
            (left / Unit::RocketLauncher.spec().hull()) as i64
        );
        // Everything falls, and never more than stands there.
        assert_eq!(
            destroyed_defences(&strike(100_000), &standing, None),
            standing
        );
        assert!(destroyed_defences(&strike(0), &standing, None).is_empty());
        assert!(destroyed_defences(&strike(5), &BTreeMap::new(), None).is_empty());
    }

    #[test]
    fn technology_and_settings_count_on_both_sides() {
        let standing = BTreeMap::from([(Unit::RocketLauncher, i64::MAX)]);
        let fallen = |strike: Strike| {
            destroyed_defences(&strike, &standing, None)
                .get(&Unit::RocketLauncher)
                .copied()
                .unwrap_or(0)
        };
        let plain = fallen(strike(10));
        assert_eq!(plain, 10 * per_missile(Unit::RocketLauncher));
        let weapons = Strike {
            weapons_technology: 10,
            ..strike(10)
        };
        assert_eq!(fallen(weapons), plain * 2);
        let armour = Strike {
            armour_technology: 10,
            ..strike(10)
        };
        assert_eq!(fallen(armour), plain / 2);
        let damage = Strike {
            damage_multiplier_milli: 2_000,
            ..strike(10)
        };
        assert_eq!(fallen(damage), plain * 2);
        let hull = Strike {
            hull_multiplier_milli: 2_000,
            ..strike(10)
        };
        assert_eq!(fallen(hull), plain / 2);
    }
}
