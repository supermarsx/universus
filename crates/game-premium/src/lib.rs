//! Rules of the premium shop that need no database.
//!
//! What is sold, for how much and for how long are settings in the tables
//! `premium_items` and `payment_packs` (PRM-007). Purchases are in
//! `platform_db::premium` and `platform_db::payments`.

#![forbid(unsafe_code)]

/// Part of what somebody bought: `percent` from `start` until `end`, in any
/// unit of time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Boost {
    pub start: i64,
    pub end: i64,
    pub percent: f64,
}

/// What boosts of one kind amount to from `now` on. They do not add up; at each
/// moment the strongest counts (PRM-005). The result has no overlaps and is in
/// the order of time.
pub fn strongest(boosts: &[Boost], now: i64) -> Vec<Boost> {
    let mut moments: Vec<i64> = boosts
        .iter()
        .flat_map(|boost| [boost.start.max(now), boost.end.max(now)])
        .collect();
    moments.sort_unstable();
    moments.dedup();

    let mut result: Vec<Boost> = Vec::new();
    for moment in moments.windows(2) {
        let (start, end) = (moment[0], moment[1]);
        let percent = boosts
            .iter()
            .filter(|boost| boost.start <= start && boost.end >= end)
            .map(|boost| boost.percent)
            .fold(0.0, f64::max);
        if percent <= 0.0 {
            continue;
        }
        match result.last_mut() {
            Some(last) if last.end == start && last.percent == percent => last.end = end,
            _ => result.push(Boost {
                start,
                end,
                percent,
            }),
        }
    }
    result
}

/// The Dark Matter that belongs to the part of a price that is paid and still
/// ours, rounded down. Nothing for nothing, everything for the whole price.
pub fn share_of_pack(dark_matter: i32, retained: i64, price: i64) -> i32 {
    if price <= 0 {
        return 0;
    }
    let share = i128::from(dark_matter.max(0)) * i128::from(retained.clamp(0, price));
    (share / i128::from(price)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boost(start: i64, end: i64, percent: f64) -> Boost {
        Boost {
            start,
            end,
            percent,
        }
    }

    #[test]
    fn the_stronger_boost_counts_and_the_weaker_one_follows() {
        let bought = [boost(0, 24, 30.0), boost(10, 82, 20.0)];
        assert_eq!(
            strongest(&bought, 10),
            [boost(10, 24, 30.0), boost(24, 82, 20.0)]
        );
        // A strong one in the middle of a weak one.
        assert_eq!(
            strongest(&[boost(0, 72, 20.0), boost(10, 34, 30.0)], 10),
            [boost(10, 34, 30.0), boost(34, 72, 20.0)]
        );
    }

    #[test]
    fn extensions_join_and_hidden_boosts_change_nothing() {
        assert_eq!(
            strongest(&[boost(0, 24, 10.0), boost(24, 48, 10.0)], 5),
            [boost(5, 48, 10.0)]
        );
        let strong = [boost(0, 24, 30.0)];
        let with_weak = [boost(0, 24, 30.0), boost(3, 20, 10.0)];
        assert_eq!(strongest(&with_weak, 3), strongest(&strong, 3));
        assert_eq!(strongest(&strong, 24), []);
        assert_eq!(
            strongest(&[boost(0, 5, 10.0), boost(9, 12, 10.0)], 0).len(),
            2
        );
    }

    #[test]
    fn a_partial_payment_gives_its_part() {
        assert_eq!(share_of_pack(500, 299, 299), 500);
        assert_eq!(share_of_pack(500, 0, 299), 0);
        assert_eq!(share_of_pack(500, 298, 299), 498);
        assert_eq!(share_of_pack(500, 900, 299), 500);
        assert_eq!(share_of_pack(500, -5, 299), 0);
        assert_eq!(share_of_pack(1_000_000, 99_999_998, 99_999_999), 999_999);
    }
}
