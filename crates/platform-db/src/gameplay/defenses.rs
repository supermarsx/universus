//! How many units of a kind one planet or moon can hold.

use game_economy::{Unit, UnitClass};

/// Silo slots gained with each level of the missile silo.
pub const SILO_SLOTS_PER_LEVEL: i64 = 10;

/// Silo slots one unit takes. 0 for anything that is not a missile.
pub const fn silo_slots(unit: Unit) -> i64 {
    match unit {
        Unit::AntiBallisticMissile => 1,
        Unit::InterplanetaryMissile => 2,
        _ => 0,
    }
}

/// Checks dome limits and silo space for `quantity` more of `unit`.
///
/// `held` is what the location already has. Count units still in the queue as
/// held, or two orders can exceed a limit that each of them respects.
pub fn check_unit_capacity(
    unit: Unit,
    quantity: i64,
    silo_level: i32,
    held: impl Fn(Unit) -> i64,
) -> Result<(), String> {
    if let Some(limit) = unit.spec().max_per_location {
        if held(unit).saturating_add(quantity) > limit {
            return Err(format!(
                "A planet can hold only {limit} {}, counting queued ones",
                rules_display_name(unit.key())
            ));
        }
    }
    if unit.class() == UnitClass::Missile {
        let capacity = i64::from(silo_level.max(0)) * SILO_SLOTS_PER_LEVEL;
        let used = Unit::of_class(UnitClass::Missile).fold(0_i64, |used, missile| {
            used.saturating_add(held(missile).saturating_mul(silo_slots(missile)))
        });
        let needed = quantity.saturating_mul(silo_slots(unit));
        if used.saturating_add(needed) > capacity {
            return Err(format!(
                "The missile silo has {} of {capacity} slots free, but {needed} are needed",
                (capacity - used).max(0)
            ));
        }
    }
    Ok(())
}

/// `metal_mine` as `Metal Mine`, for every key of the rules tables.
pub fn rules_display_name(key: &str) -> String {
    key.split('_')
        .map(|word| {
            let mut characters = word.chars();
            characters
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + characters.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dome_is_unique_and_other_defences_are_not() {
        let one = |_| 1;
        assert!(check_unit_capacity(Unit::SmallShieldDome, 1, 0, |_| 0).is_ok());
        assert!(check_unit_capacity(Unit::SmallShieldDome, 2, 0, |_| 0).is_err());
        assert!(check_unit_capacity(Unit::SmallShieldDome, 1, 0, one).is_err());
        assert!(check_unit_capacity(Unit::RocketLauncher, 1_000, 0, one).is_ok());
    }

    #[test]
    fn missiles_share_the_slots_of_the_silo() {
        let held = |unit| match unit {
            Unit::AntiBallisticMissile => 6,
            Unit::InterplanetaryMissile => 5,
            _ => 1_000,
        };
        // Level 2 has 20 slots, of which 6 + 5 * 2 are taken.
        assert!(check_unit_capacity(Unit::AntiBallisticMissile, 4, 2, held).is_ok());
        assert!(check_unit_capacity(Unit::AntiBallisticMissile, 5, 2, held).is_err());
        assert!(check_unit_capacity(Unit::InterplanetaryMissile, 2, 2, held).is_ok());
        assert!(check_unit_capacity(Unit::InterplanetaryMissile, 3, 2, held).is_err());
        assert!(check_unit_capacity(Unit::AntiBallisticMissile, 1, 0, |_| 0).is_err());
    }

    #[test]
    fn names_are_readable() {
        assert_eq!(rules_display_name("metal_mine"), "Metal Mine");
        assert_eq!(rules_display_name("shipyard"), "Shipyard");
    }
}
