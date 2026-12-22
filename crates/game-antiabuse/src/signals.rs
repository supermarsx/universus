//! From numbers to findings.

use serde::Serialize;
use serde_json::{json, Value};

use crate::{Mode, Rule, RuleAction, CASE_SEVERITY};

/// What a rule found. The evidence is for staff only.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finding {
    pub severity: i32,
    pub evidence: Value,
}

impl Finding {
    /// Whether a person has to look at it. What is less severe is a note about
    /// the player that staff can look up.
    pub fn opens_case(&self, rule: &Rule) -> bool {
        rule.action != RuleAction::Note && self.severity >= CASE_SEVERITY
    }

    /// Whether it is a note of which several are worth a case. The least severe
    /// ones never are.
    pub fn adds_up(&self, rule: &Rule) -> bool {
        rule.action != RuleAction::Note && self.severity == CASE_SEVERITY - 1
    }

    /// The same as the last of so many notes that a person has to look.
    /// `earlier` counts those before it. It stays weak evidence.
    pub fn raised(mut self, repeated: &Rule, earlier: i64) -> Option<Self> {
        if repeated.mode != Mode::Active || earlier + 1 < repeated.param("notes") {
            return None;
        }
        self.severity = repeated.severity;
        if let Some(evidence) = self.evidence.as_object_mut() {
            evidence.insert("earlierNotes".to_string(), json!(earlier));
        }
        Some(self)
    }
}

/// Two accounts that were used from the same network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharedAccess {
    /// Days on which both were.
    pub days: i64,
    /// Of these, days on which the browser was the same as well.
    pub same_device_days: i64,
    /// Accounts of the universe on the busiest network they shared.
    pub accounts_on_network: i64,
    /// Both have declared that they live together (ANT-008).
    pub declared: bool,
}

pub fn shared_access(rule: &Rule, seen: SharedAccess) -> Option<Finding> {
    if seen.days < rule.param("min_shared_days") {
        return None;
    }
    let crowd = seen.accounts_on_network > rule.param("crowd_size");
    // Never above 2, so that it can never count towards a ban (ANT-007).
    let severity = if seen.declared || crowd {
        1
    } else {
        rule.severity.min(2)
    };
    Some(Finding {
        severity,
        evidence: json!({
            "sharedDays": seen.days,
            "sameDeviceDays": seen.same_device_days,
            "accountsOnNetwork": seen.accounts_on_network,
            "crowdedNetwork": crowd,
            "declaredHousehold": seen.declared,
        }),
    })
}

/// Transports from one account to another. Values are in units of the reference
/// price of the market.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transfers {
    pub transports: i64,
    pub sent_value: i64,
    /// Sent less what came back, over the longer time that a loan may take. One
    /// return must not excuse every later gift.
    pub balance_value: i64,
    /// Of the sender, with every mine at full power.
    pub daily_production_value: i64,
    pub sender_points: i64,
    pub receiver_points: i64,
}

/// ANT-003, against real production, and without what came back.
pub fn pushing(rule: &Rule, seen: Transfers) -> Option<Finding> {
    if seen.sender_points < rule.param("min_points") {
        return None;
    }
    let net = i128::from(seen.sent_value.min(seen.balance_value));
    let production =
        i128::from(seen.daily_production_value.max(1)) * i128::from(rule.window_hours) / 24;
    if net <= 0 || net * 100 <= production * i128::from(rule.param("share_percent")) {
        return None;
    }
    let to_weaker = seen.receiver_points < seen.sender_points;
    let severity = if to_weaker {
        rule.severity
            .min(rule.param("weaker_receiver_severity") as i32)
    } else {
        rule.severity
    };
    Some(Finding {
        severity,
        evidence: json!({
            "transports": seen.transports,
            "sentValue": seen.sent_value,
            "balanceValue": seen.balance_value,
            "dailyProductionValue": seen.daily_production_value,
            "percentOfProduction": (net * 100 / production.max(1)).min(1_000_000) as i64,
            "senderPoints": seen.sender_points,
            "receiverPoints": seen.receiver_points,
        }),
    })
}

/// Resources that one member paid into a treasury and another one took out,
/// measured like gifts. The withdrawals take the place of the transports.
pub fn alliance_treasury(rule: &Rule, seen: Transfers) -> Option<Finding> {
    let mut finding = pushing(rule, seen)?;
    if let Some(evidence) = finding.evidence.as_object_mut() {
        if let Some(withdrawals) = evidence.remove("transports") {
            evidence.insert("withdrawals".to_string(), withdrawals);
        }
    }
    Some(finding)
}

/// Trades between two accounts, seen from the one that lost by them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trades {
    pub trades: i64,
    /// What the loser gave, and got for it.
    pub given_value: i64,
    pub received_value: i64,
    pub daily_production_value: i64,
}

pub fn one_sided_trade(rule: &Rule, seen: Trades) -> Option<Finding> {
    if seen.trades < rule.param("min_trades") || seen.given_value <= 0 {
        return None;
    }
    let loss = i128::from(seen.given_value) - i128::from(seen.received_value);
    let percent = loss * 100 / i128::from(seen.given_value);
    let of_production = loss * 100 / i128::from(seen.daily_production_value.max(1));
    if percent < i128::from(rule.param("advantage_percent"))
        || of_production < i128::from(rule.param("min_loss_percent"))
    {
        return None;
    }
    Some(Finding {
        severity: rule.severity,
        evidence: json!({
            "trades": seen.trades,
            "givenValue": seen.given_value,
            "receivedValue": seen.received_value,
            "lossPercent": percent as i64,
            "lossPercentOfDailyProduction": of_production.min(1_000_000) as i64,
        }),
    })
}

/// The moments at which a player did something, in seconds and in order.
pub fn automation(rule: &Rule, times: &[i64]) -> Option<Finding> {
    if (times.len() as i64) < rule.param("min_actions") {
        return None;
    }
    let mut pauses: Vec<i64> = times.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let longest = pauses.iter().copied().max().unwrap_or_default();
    let span = times[times.len() - 1] - times[0];
    let no_rest =
        span >= rule.param("rest_days") * 86_400 && longest < rule.param("rest_minutes") * 60;

    pauses.retain(|pause| *pause >= rule.param("min_interval_seconds"));
    pauses.sort_unstable();
    let width = 2 * rule.param("tolerance_seconds");
    // The most pauses that are equal within the tolerance.
    let (mut start, mut most, mut usual) = (0, 0, 0);
    for end in 0..pauses.len() {
        while pauses[end] - pauses[start] > width {
            start += 1;
        }
        if end + 1 - start > most {
            most = end + 1 - start;
            usual = pauses[start + (end - start) / 2];
        }
    }
    let share = most * 100 / pauses.len().max(1);
    let regular = pauses.len() as i64 * 2 >= rule.param("min_actions")
        && share as i64 >= rule.param("regular_percent");

    // Somebody who hardly sleeps may be ill, or two people. A rhythm to the
    // second is a machine.
    let severity = match (regular, no_rest) {
        (true, true) => (rule.severity + 1).min(5),
        (true, false) => rule.severity,
        (false, true) => (rule.severity - 1).max(1),
        (false, false) => return None,
    };
    Some(Finding {
        severity,
        evidence: json!({
            "actions": times.len(),
            "days": span / 86_400,
            "longestPauseMinutes": longest / 60,
            "usualPauseSeconds": usual,
            "regularPercent": share,
            "regular": regular,
            "noRest": no_rest,
        }),
    })
}

/// Whether a finding may count towards a ban (ANT-005). `verdict` is what a
/// person said: true if it was a breach.
pub fn counts_towards_ban(is_strong: bool, verdict: Option<bool>) -> bool {
    verdict.unwrap_or(is_strong)
}

/// Whether findings in open cases are enough for a ban (ANT-005).
/// Returns those that count.
pub fn violations_that_ban(rule: &Rule, unresolved: &[(i64, i32)]) -> Option<Vec<i64>> {
    let counted: Vec<i64> = unresolved
        .iter()
        .filter(|(_, severity)| i64::from(*severity) >= rule.param("min_severity"))
        .map(|(id, _)| *id)
        .collect();
    (counted.len() as i64 >= rule.param("violations")).then_some(counted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RuleKey;
    use crate::RuleKey::{Automation, OneSidedTrade, Pushing, RepeatedViolations};

    fn rule(key: RuleKey) -> Rule {
        Rule::default_for(key)
    }

    const GIFT: Transfers = Transfers {
        transports: 2,
        sent_value: 60_000,
        balance_value: 60_000,
        daily_production_value: 100_000,
        sender_points: 2_000,
        receiver_points: 9_000,
    };

    #[test]
    fn ant_003_more_than_half_a_day_of_real_production() {
        let found = pushing(&rule(Pushing), GIFT).unwrap();
        assert_eq!(found.severity, 2, "one gift is a note");
        assert_eq!(found.evidence["percentOfProduction"], 60);
        for honest in [
            Transfers {
                sent_value: 50_000,
                ..GIFT
            },
            Transfers {
                balance_value: 40_000,
                ..GIFT
            },
            Transfers {
                daily_production_value: 1_000_000,
                ..GIFT
            },
            Transfers {
                sender_points: 999,
                ..GIFT
            },
        ] {
            assert_eq!(pushing(&rule(Pushing), honest), None, "{honest:?}");
        }
    }

    #[test]
    fn help_for_somebody_weaker_never_counts_towards_a_ban() {
        let help = Transfers {
            receiver_points: 100,
            ..GIFT
        };
        let found = pushing(&rule(Pushing), help).unwrap();
        assert_eq!(found.severity, 1);
        assert!(!found.adds_up(&rule(Pushing)), "nor does it become a case");
        let repeated = rule(RepeatedViolations);
        assert_eq!(violations_that_ban(&repeated, &[(1, 2); 9]), None);
    }

    #[test]
    fn extreme_amounts_do_not_overflow() {
        let huge = Transfers {
            sent_value: i64::MAX,
            balance_value: i64::MAX,
            daily_production_value: 0,
            ..GIFT
        };
        assert!(pushing(&rule(Pushing), huge).is_some());
        let trades = Trades {
            trades: 3,
            given_value: i64::MAX,
            received_value: 0,
            daily_production_value: 0,
        };
        assert!(one_sided_trade(&rule(OneSidedTrade), trades).is_some());
    }

    #[test]
    fn ant_007_and_008_shared_addresses_are_flagged_or_noted() {
        let pair = SharedAccess {
            days: 10,
            same_device_days: 10,
            accounts_on_network: 2,
            declared: false,
        };
        let access = rule(RuleKey::SharedAccess);
        let found = shared_access(&access, pair).unwrap();
        assert_eq!(found.severity, 2);
        assert!(!found.opens_case(&access) && found.adds_up(&access));
        for quieter in [
            SharedAccess {
                declared: true,
                ..pair
            },
            SharedAccess {
                accounts_on_network: 30,
                ..pair
            },
        ] {
            let found = shared_access(&access, quieter).unwrap();
            assert_eq!(found.severity, 1, "lowered, not hidden");
            assert!(!found.opens_case(&access) && !found.adds_up(&access));
        }
        assert_eq!(
            shared_access(&access, SharedAccess { days: 1, ..pair }),
            None
        );
    }

    #[test]
    fn repeated_notes_are_worth_a_look() {
        let repeated = rule(RuleKey::RepeatedNotes);
        let note = Finding {
            severity: 2,
            evidence: json!({"a": 1}),
        };
        assert_eq!(note.clone().raised(&repeated, 2), None);
        let raised = note.clone().raised(&repeated, 3).unwrap();
        assert_eq!(raised.severity, 3);
        assert_eq!(raised.evidence, json!({"a": 1, "earlierNotes": 3}));
        assert!(raised.opens_case(&rule(Pushing)));
        let off = Rule {
            mode: Mode::Off,
            ..repeated
        };
        assert_eq!(note.raised(&off, 9), None);
    }

    #[test]
    fn a_clock_is_a_machine_and_an_uneven_player_is_not() {
        let automation_rule = rule(Automation);
        let clock: Vec<i64> = (0..80).map(|step| step * 600 + step % 2).collect();
        assert_eq!(automation(&automation_rule, &clock).unwrap().severity, 3);
        let tireless: Vec<i64> = (0..800).map(|step| step * 600).collect();
        assert_eq!(automation(&automation_rule, &tireless).unwrap().severity, 4);
        // Every pause differs, and there is a night.
        let person: Vec<i64> = (0..5)
            .flat_map(|day| (0..40).map(move |step| day * 86_400 + step * step * 30))
            .collect();
        assert_eq!(automation(&automation_rule, &person), None);
        assert_eq!(automation(&automation_rule, &clock[..20]), None);
        assert_eq!(automation(&automation_rule, &[]), None);
    }

    #[test]
    fn a_trade_is_one_sided_only_if_it_costs_something() {
        let trades = Trades {
            trades: 3,
            given_value: 100_000,
            received_value: 50_000,
            daily_production_value: 100_000,
        };
        let trade_rule = rule(OneSidedTrade);
        assert_eq!(
            one_sided_trade(&trade_rule, trades).unwrap().evidence["lossPercent"],
            50
        );
        for honest in [
            Trades {
                trades: 2,
                ..trades
            },
            Trades {
                received_value: 80_000,
                ..trades
            },
            Trades {
                daily_production_value: 10_000_000,
                ..trades
            },
        ] {
            assert_eq!(one_sided_trade(&trade_rule, honest), None, "{honest:?}");
        }
    }

    #[test]
    fn ant_005_a_person_overrules_the_strength_of_the_evidence() {
        assert!(counts_towards_ban(true, None) && counts_towards_ban(false, Some(true)));
        assert!(!counts_towards_ban(false, None) && !counts_towards_ban(true, Some(false)));
    }

    #[test]
    fn ant_005_three_unresolved_violations_of_severity_three() {
        let repeated = rule(RepeatedViolations);
        let found = [(4, 3), (5, 2), (7, 4), (9, 3)];
        assert_eq!(violations_that_ban(&repeated, &found), Some(vec![4, 7, 9]));
        assert_eq!(violations_that_ban(&repeated, &found[..3]), None);
    }
}
