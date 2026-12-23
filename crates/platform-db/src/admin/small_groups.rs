//! Figures about few people say something about each of them, so they are
//! withheld (ANA-003), and with them every figure from which they could be
//! worked out.

/// A figure about fewer people than this is not given to anybody.
pub const SMALLEST_GROUP: i64 = 5;

/// The largest group whose figure is withheld.
const LARGEST_HIDDEN: i64 = SMALLEST_GROUP - 1;

pub(crate) fn large_enough(people: i64) -> Option<i64> {
    (people >= SMALLEST_GROUP).then_some(people)
}

/// Whether two figures, the smaller one a part of the larger, may stand beside
/// each other: the people in one and not in the other are a group as well.
fn may_stand_beside(whole: i64, part: i64) -> bool {
    let rest = whole - part;
    rest == 0 || rest >= SMALLEST_GROUP
}

/// The active players of a month, given those of each of its days. Whoever was
/// active in the month was so on one of the days. If the days that are shown
/// cannot account for all of them, the month tells about the withheld days: it
/// is withheld too as soon as it would prove that anybody was active on a
/// certain one of them.
pub(crate) fn month_beside_days(month: i64, days: &[i64]) -> Option<i64> {
    let shown: i64 = days.iter().filter(|day| **day >= SMALLEST_GROUP).sum();
    let hidden = days.iter().filter(|day| **day < SMALLEST_GROUP).count() as i64;
    let unaccounted = month - shown;
    large_enough(month).filter(|_| hidden == 0 || unaccounted <= LARGEST_HIDDEN * (hidden - 1))
}

/// Of `(registered, returned)` per span, what may be shown. The spans are in
/// order, the shortest first, so that each group contains the next one.
pub(crate) fn retention(spans: &[(i64, i64)]) -> Vec<(Option<i64>, Option<i64>)> {
    let (mut wider, mut wider_returned) = (None, None);
    spans
        .iter()
        .map(|(registered, returned)| {
            let shown = large_enough(*registered)
                .filter(|part| wider.is_none_or(|whole| may_stand_beside(whole, *part)));
            wider = shown.or(wider);
            // "All but one came back" is about the one.
            let back = shown.and_then(|whole| {
                large_enough(*returned)
                    .filter(|part| may_stand_beside(whole, *part))
                    .filter(|part| {
                        wider_returned.is_none_or(|wider| may_stand_beside(wider, *part))
                    })
            });
            wider_returned = back.or(wider_returned);
            (shown, back)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::hash::Hash;

    /// Everything that leads to the same answer, as somebody would work it out
    /// who knows the rule and tries every possibility.
    fn by_answer<T: Copy, A: Hash + Eq>(all: &[T], answer: impl Fn(&T) -> A) -> HashMap<A, Vec<T>> {
        let mut found: HashMap<A, Vec<T>> = HashMap::new();
        for one in all {
            found.entry(answer(one)).or_default().push(*one);
        }
        found
    }

    fn has_one_value<T>(possible: &[T], value: impl Fn(&T) -> i64) -> bool {
        possible.iter().map(value).collect::<HashSet<_>>().len() == 1
    }

    #[test]
    fn no_withheld_day_can_be_worked_out_from_the_month() {
        let mut all = Vec::new();
        for days in (0..7 * 7 * 7).map(|n| [n % 7, n / 7 % 7, n / 49]) {
            let most = *days.iter().max().unwrap();
            for month in most..=days.iter().sum() {
                all.push((days, month));
            }
        }
        let answers = by_answer(&all, |(days, month)| {
            (days.map(large_enough), month_beside_days(*month, days))
        });
        for ((days, month), possible) in &answers {
            for (at, day) in days.iter().enumerate() {
                assert!(
                    day.is_some() || !has_one_value(possible, |(days, _)| days[at]),
                    "day {at} is known from {days:?} and {month:?}"
                );
            }
            assert!(
                month.is_some() || !has_one_value(possible, |(_, month)| *month),
                "the month is known from {days:?}"
            );
        }
        // And it is not simply all withheld.
        assert_eq!(month_beside_days(12, &[6, 6, 5]), Some(12));
        assert_eq!(month_beside_days(40, &[3; 30]), Some(40));
        assert_eq!(month_beside_days(9, &[5, 4]), None);
        assert_eq!(month_beside_days(5, &[5, 0]), Some(5));
        assert_eq!(month_beside_days(4, &[4, 0]), None);
    }

    #[test]
    fn no_small_group_can_be_worked_out_from_the_players_who_came_back() {
        const MOST: i64 = 11;
        let mut nested = Vec::new();
        for one in 0..=MOST {
            for seven in 0..=one {
                nested.extend((0..=seven).map(|thirty| [one, seven, thirty]));
            }
        }
        let mut all = Vec::new();
        for registered in &nested {
            for returned in &nested {
                if (0..3).all(|at| returned[at] <= registered[at]) {
                    all.push([0, 1, 2].map(|at| (registered[at], returned[at])));
                }
            }
        }
        type Figure = fn(&[(i64, i64); 3]) -> i64;
        let groups: &[(&str, Figure)] = &[
            ("registered 1", |spans| spans[0].0),
            ("registered 7", |spans| spans[1].0),
            ("registered 30", |spans| spans[2].0),
            ("returned 1", |spans| spans[0].1),
            ("returned 7", |spans| spans[1].1),
            ("returned 30", |spans| spans[2].1),
            ("stayed away 1", |spans| spans[0].0 - spans[0].1),
            ("stayed away 7", |spans| spans[1].0 - spans[1].1),
            ("stayed away 30", |spans| spans[2].0 - spans[2].1),
            ("registered 1 to 7", |spans| spans[0].0 - spans[1].0),
            ("registered 7 to 30", |spans| spans[1].0 - spans[2].0),
            ("registered 1 to 30", |spans| spans[0].0 - spans[2].0),
            ("returned 1 to 7", |spans| spans[0].1 - spans[1].1),
            ("returned 7 to 30", |spans| spans[1].1 - spans[2].1),
            ("returned 1 to 30", |spans| spans[0].1 - spans[2].1),
        ];
        for (answer, possible) in by_answer(&all, |spans| retention(spans)) {
            for (name, figure) in groups {
                let value = figure(&possible[0]);
                assert!(
                    !(1..SMALLEST_GROUP).contains(&value) || !has_one_value(&possible, figure),
                    "{name} is known to be {value} from {answer:?}"
                );
            }
        }
        assert_eq!(
            retention(&[(20, 12), (20, 6), (10, 5)]),
            [(Some(20), Some(12)), (Some(20), Some(6)), (Some(10), None),],
        );
        assert_eq!(retention(&[(10, 9)]), [(Some(10), None)], "all but one");
        assert_eq!(retention(&[(4, 4)]), [(None, None)]);
    }
}
