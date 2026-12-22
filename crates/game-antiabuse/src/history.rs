//! What passed between two accounts, looked at transfer by transfer.
//!
//! The answer does not depend on when somebody looks: a worker that stood still
//! for days finds what one that looked every minute would have found.

use crate::Rule;

const HOUR: i64 = 3_600;

/// Findings about the same two accounts are at least this far apart. Several
/// fleets of one evening are one gift.
pub const SAME_OCCASION_SECONDS: i64 = 6 * HOUR;

/// Something that went from one account to another, or came back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exchange {
    /// In microseconds.
    pub at: i64,
    pub given: i64,
    pub received: i64,
}

/// The sums at the moment of one exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sums {
    /// Exchanges in which something was given.
    pub times: i64,
    pub given: i64,
    pub received: i64,
    /// Given less received, over the longer time that a loan may take. What came
    /// back later, but before anybody looked, counts as well.
    pub balance: i64,
}

/// Goes through `exchanges`, in order of time, and returns when `judge` found
/// something. Looks at those after `after`. What happened until `covered` is
/// part of an earlier finding, and `balance_hours` says how long a loan may take.
pub fn occasions<T>(
    rule: &Rule,
    exchanges: &[Exchange],
    after: i64,
    covered: Option<i64>,
    balance_hours: i64,
    judge: impl Fn(Sums) -> Option<T>,
) -> Vec<(i64, T)> {
    const MICROS: i64 = 1_000_000;
    let mut covered = covered;
    let mut found = Vec::new();
    for last in exchanges.iter().filter(|exchange| exchange.at > after) {
        if last.given == 0
            || covered.is_some_and(|until| last.at < until + SAME_OCCASION_SECONDS * MICROS)
        {
            continue;
        }
        let window = last.at - i64::from(rule.window_hours) * HOUR * MICROS;
        let since = covered.map_or(window, |until| until.max(window));
        let loan = last.at - balance_hours * HOUR * MICROS;
        let mut sums = Sums {
            times: 0,
            given: 0,
            received: 0,
            balance: 0,
        };
        for exchange in exchanges {
            if exchange.at > since && exchange.at <= last.at {
                sums.times += i64::from(exchange.given > 0);
                sums.given = sums.given.saturating_add(exchange.given);
                sums.received = sums.received.saturating_add(exchange.received);
            }
            if exchange.at > loan {
                if exchange.at <= last.at {
                    sums.balance = sums.balance.saturating_add(exchange.given);
                }
                sums.balance = sums.balance.saturating_sub(exchange.received);
            }
        }
        if let Some(finding) = judge(sums) {
            covered = Some(last.at);
            found.push((last.at, finding));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pushing, RuleKey, Transfers};

    const HOURS: i64 = HOUR * 1_000_000;

    fn gift(hour: i64, given: i64) -> Exchange {
        Exchange {
            at: hour * HOURS,
            given,
            received: 0,
        }
    }

    fn found(exchanges: &[Exchange], after: i64, covered: Option<i64>) -> Vec<i64> {
        let rule = Rule::default_for(RuleKey::Pushing);
        occasions(&rule, exchanges, after, covered, 168, |sums| {
            pushing(
                &rule,
                Transfers {
                    transports: sums.times,
                    sent_value: sums.given,
                    balance_value: sums.balance,
                    daily_production_value: 100,
                    sender_points: 2_000,
                    receiver_points: 9_000,
                },
            )
        })
        .into_iter()
        .map(|(at, _)| at / HOURS)
        .collect()
    }

    #[test]
    fn looking_late_or_in_parts_finds_the_same() {
        let all: Vec<Exchange> = (0..400)
            .map(|index| gift(100 + index * 5, 20 + index % 30))
            .collect();
        let whole = found(&all, 0, None);
        assert!(whole.len() > 50);
        for step in [1, 7, 60, 399] {
            let (mut parts, mut after, mut covered) = (Vec::new(), 0, None);
            for end in (0..all.len()).step_by(step).chain([all.len()]) {
                parts.extend(found(&all[..end], after, covered));
                covered = parts.last().map(|hour| hour * HOURS);
                // Some are looked at twice.
                after = all[..end].last().map_or(0, |last| last.at - 20 * HOURS);
            }
            assert_eq!(parts, whole, "{step}");
        }
    }

    #[test]
    fn fleets_of_one_evening_are_one_gift_and_a_loan_that_came_back_is_none() {
        let evening = [gift(100, 60), gift(101, 60), gift(103, 60)];
        assert_eq!(found(&evening, 0, None), [100]);
        let next_day = [&evening[..], &[gift(124, 60)]].concat();
        assert_eq!(found(&next_day, 0, None), [100, 124]);
        let back = Exchange {
            at: 105 * HOURS,
            given: 0,
            received: 180,
        };
        assert!(found(&[&evening[..], &[back]].concat(), 0, None).is_empty());
    }

    #[test]
    fn small_gifts_of_one_day_add_up() {
        let day = [gift(100, 30), gift(110, 30), gift(140, 30)];
        assert_eq!(found(&day, 0, None), [110]);
    }
}
