//! Rules of joint attacks and of the alliance depot (section 9 of the game
//! rules). Times are Unix seconds.

/// Players in one joint attack (ACS-002).
pub const MIN_PARTICIPANTS: i32 = 2;
pub const MAX_PARTICIPANTS: i32 = 16;

/// Longest stay at the planet or moon of an ally, extensions included (ACS-008).
pub const MAX_HOLD_SECONDS: i64 = 48 * 60 * 60;

/// The latest time a joining fleet may arrive (ACS-004). `delay_percent` is the
/// part of the remaining time by which it may hold up the group.
pub fn latest_arrival(rendezvous: i64, now: i64, delay_percent: i64) -> i64 {
    let remaining = i128::from(rendezvous.saturating_sub(now).max(0));
    let delay = remaining * i128::from(delay_percent.max(0)) / 100;
    rendezvous.saturating_add(i64::try_from(delay).unwrap_or(i64::MAX))
}

/// The last second at which a fleet that needs `flight_seconds` can start and
/// still be accepted (ACS-003). It is in the past if it is already too late.
///
/// The allowed delay shrinks while the player waits, so this is the solution of
/// `start + flight <= rendezvous + percent * (rendezvous - start)`.
pub fn latest_departure(rendezvous: i64, flight_seconds: i64, delay_percent: i64) -> i64 {
    let percent = i128::from(delay_percent.max(0));
    let needed = i128::from(flight_seconds) * 100;
    let before =
        needed.div_euclid(100 + percent) + i128::from(needed.rem_euclid(100 + percent) > 0);
    let start = i128::from(rendezvous) - before;
    i64::try_from(start).unwrap_or(i64::MIN)
}

/// Deuterium for `seconds` more of holding, for a fleet that burns
/// `units_per_ten_hours` in ten hours. At least 1 (FLT-011).
pub fn holding_fuel(units_per_ten_hours: i128, seconds: i64) -> Option<i64> {
    let whole = units_per_ten_hours.checked_mul(i128::from(seconds))?;
    let fuel = whole.div_euclid(36_000) + i128::from(whole.rem_euclid(36_000) > 0);
    i64::try_from(fuel.max(1)).ok()
}

/// What a depot of this level may still hand out in the current hour (ACS-011).
pub fn depot_allowance(level: i32, per_level_and_hour: i64, given_in_last_hour: i64) -> i64 {
    per_level_and_hour
        .saturating_mul(i64::from(level.max(0)))
        .saturating_sub(given_in_last_hour)
        .max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fleet_may_hold_up_the_group_by_three_tenths_of_the_remaining_time() {
        assert_eq!(latest_arrival(2_000, 1_000, 30), 2_300);
        assert_eq!(latest_arrival(2_000, 1_997, 30), 2_000);
        assert_eq!(latest_arrival(2_000, 1_000, 0), 2_000);
        assert_eq!(latest_arrival(2_000, 3_000, 30), 2_000);
        assert_eq!(latest_arrival(i64::MAX, 0, 100), i64::MAX);
    }

    #[test]
    fn the_latest_departure_is_accepted_and_one_second_later_is_not() {
        for percent in [0, 7, 30, 100] {
            for flight in [1, 59, 100, 1_301, 86_400] {
                let rendezvous = 1_000_000;
                let start = latest_departure(rendezvous, flight, percent);
                let accepted =
                    |start: i64| start + flight <= latest_arrival(rendezvous, start, percent);
                assert!(accepted(start), "{percent}% {flight}s");
                assert!(!accepted(start + 1), "{percent}% {flight}s");
            }
        }
    }

    #[test]
    fn holding_costs_a_tenth_of_the_flight_fuel_figure_an_hour_and_at_least_one() {
        assert_eq!(holding_fuel(1_000, 3_600), Some(100));
        assert_eq!(holding_fuel(1_000, 3_601), Some(101));
        assert_eq!(holding_fuel(1, 60), Some(1));
        assert_eq!(holding_fuel(i128::MAX, 3_600), None);
        assert_eq!(holding_fuel(i128::from(i64::MAX), 172_800), None);
    }

    #[test]
    fn a_depot_gives_its_hourly_amount_and_no_more() {
        assert_eq!(depot_allowance(3, 10_000, 0), 30_000);
        assert_eq!(depot_allowance(3, 10_000, 29_999), 1);
        assert_eq!(depot_allowance(3, 10_000, 40_000), 0);
        assert_eq!(depot_allowance(0, 10_000, 0), 0);
        assert_eq!(depot_allowance(i32::MAX, i64::MAX, 0), i64::MAX);
    }
}
