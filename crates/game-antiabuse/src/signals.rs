//! From numbers to findings.

use serde::Serialize;
use serde_json::{json, Value};

use crate::{Mode, Rule, RuleAction, CASE_SEVERITY};

/// The production of eight times the window of the rule.
const MUCH_GIVEN: i64 = 800;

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

    /// How much was given away, in percent of what the giver produces meanwhile.
    /// `None` if that is not what the rule looks at.
    pub fn percent_given(&self) -> Option<i64> {
        self.evidence["percentOfProduction"].as_i64()
    }

    /// The same as the last of so many notes that a person has to look.
    /// `earlier` counts those before it, and `earlier_percent` is what was given
    /// away in them. It stays weak evidence.
    pub fn raised(mut self, repeated: &Rule, earlier: i64, earlier_percent: i64) -> Option<Self> {
        let notes = repeated.param("notes");
        if repeated.mode != Mode::Active || earlier + 1 < notes {
            return None;
        }
        // Some presents to a newcomer, or help in a week of war, are few and small.
        // Whoever feeds an account does it more often or gives more.
        let few = (earlier + 1) * 2 < notes * 3;
        if few
            && self
                .percent_given()
                .is_some_and(|last| last + earlier_percent < MUCH_GIVEN)
        {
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
    use crate::RuleKey::{OneSidedTrade, Pushing, RepeatedViolations};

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
        assert_eq!(note.clone().raised(&repeated, 2, 0), None);
        let raised = note.clone().raised(&repeated, 3, 0).unwrap();
        assert_eq!(raised.severity, 3);
        assert_eq!(raised.evidence, json!({"a": 1, "earlierNotes": 3}));
        assert!(raised.opens_case(&rule(Pushing)));
        let off = Rule {
            mode: Mode::Off,
            ..repeated.clone()
        };
        assert_eq!(note.raised(&off, 9, 9_000), None);
        // Few gifts have to be large ones.
        let gift = pushing(&rule(Pushing), GIFT).unwrap();
        assert_eq!(gift.percent_given(), Some(60));
        let raised = |earlier, percent| gift.clone().raised(&repeated, earlier, percent);
        assert!(raised(3, 739).is_none() && raised(4, 739).is_none());
        assert!(raised(3, 740).is_some() && raised(5, 0).is_some());
        assert!(raised(2, 9_000).is_none());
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
