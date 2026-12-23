//! Which rule decides about a call.

use serde::Serialize;
use serde_json::{Map, Value};

use crate::document::{
    minutes, name_matches, ArgumentLimit, Budget, Effect, Policy, Rate, Rule, Server,
};
use crate::{Day, TimeWindow};

/// Who wants to call what. The client's name is what the client says it is.
#[derive(Debug, Clone, Copy)]
pub struct Call<'a> {
    pub server: Server,
    pub roles: &'a [String],
    pub universe_id: i64,
    pub user_id: i64,
    pub client: Option<&'a str>,
    pub tool: &'a str,
    /// `None` asks whether some arguments could be allowed, for the tool list.
    pub arguments: Option<&'a Map<String, Value>>,
    pub now_unix: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Rule,
    NoRule,
    ServerOff,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rule => "rule",
            Self::NoRule => "no_rule",
            Self::ServerOff => "server_off",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    pub effect: Effect,
    pub reason: Reason,
    /// The deciding rule.
    pub rule: Option<String>,
    /// To be counted for an allowed call.
    pub rates: Vec<Rate>,
    pub budgets: Vec<Budget>,
}

impl Policy {
    pub fn decide(&self, call: &Call<'_>) -> Decision {
        let on = match call.server {
            Server::Player => self.servers.player,
            Server::Staff => self.servers.staff,
        };
        if !on {
            return Decision {
                effect: Effect::Deny,
                reason: Reason::ServerOff,
                rule: None,
                rates: Vec::new(),
                budgets: Vec::new(),
            };
        }
        let first = |effect| {
            self.rules
                .iter()
                .find(|rule| rule.enabled && rule.effect == effect && rule.matches(call))
        };
        match [Effect::Deny, Effect::NeedsApproval, Effect::Allow]
            .into_iter()
            .find_map(first)
        {
            Some(rule) => Decision {
                effect: rule.effect,
                reason: Reason::Rule,
                rule: Some(rule.id.clone()),
                rates: rule.rates.clone(),
                budgets: rule.budgets.clone(),
            },
            None => Decision {
                effect: Effect::Deny,
                reason: Reason::NoRule,
                rule: None,
                rates: Vec::new(),
                budgets: Vec::new(),
            },
        }
    }
}

impl Rule {
    fn matches(&self, call: &Call<'_>) -> bool {
        fn any<T>(list: &[T], hit: impl Fn(&T) -> bool) -> bool {
            list.is_empty() || list.iter().any(hit)
        }
        any(&self.servers, |server| *server == call.server)
            && any(&self.roles, |role| call.roles.contains(role))
            && any(&self.people, |person| {
                (person.universe_id, person.user_id) == (call.universe_id, call.user_id)
            })
            && any(&self.clients, |client| {
                call.client
                    .is_some_and(|name| name.eq_ignore_ascii_case(client))
            })
            && any(&self.tools, |tool| name_matches(tool, call.tool))
            && any(&self.universes, |universe| *universe == call.universe_id)
            && self
                .time
                .as_ref()
                .is_none_or(|time| time.holds(call.now_unix))
            && self.arguments_match(call.arguments)
    }

    fn arguments_match(&self, arguments: Option<&Map<String, Value>>) -> bool {
        if self.arguments.is_empty() {
            return true;
        }
        let allows = self.effect == Effect::Allow;
        let Some(arguments) = arguments else {
            // Some arguments may satisfy an allow rule, and some may escape the
            // others, so the tool stays in the list.
            return allows;
        };
        self.arguments.iter().all(|limit| {
            match arguments.get(&limit.name).filter(|value| !value.is_null()) {
                None => !allows,
                Some(value) => limit.holds(value).unwrap_or(!allows),
            }
        })
    }
}

impl ArgumentLimit {
    /// `None` if the value has a type that the limit says nothing about.
    fn holds(&self, value: &Value) -> Option<bool> {
        let mut holds = true;
        if self.min.is_some() || self.max.is_some() {
            let number = value.as_i64()?;
            holds &= self.min.is_none_or(|min| number >= min)
                && self.max.is_none_or(|max| number <= max);
        }
        if let Some(length) = self.max_length {
            holds &= value.as_str()?.chars().count() <= length;
        }
        if let Some(values) = &self.one_of {
            holds &= values.contains(value);
        }
        Some(holds)
    }
}

const DAY: i64 = 86_400;

impl TimeWindow {
    fn holds(&self, now: i64) -> bool {
        if self.not_before_unix.is_some_and(|start| now < start)
            || self.not_after_unix.is_some_and(|end| now >= end)
        {
            return false;
        }
        let minute = now.rem_euclid(DAY) / 60;
        let on_day = |day: i64| self.days.is_empty() || self.days.contains(&weekday(day));
        let today = now.div_euclid(DAY);
        let clock = |text: &Option<String>| text.as_deref().and_then(minutes);
        match (clock(&self.from), clock(&self.until)) {
            (Some(from), Some(until)) if from < until => {
                (from..until).contains(&minute) && on_day(today)
            }
            (Some(from), Some(until)) => {
                (minute >= from && on_day(today)) || (minute < until && on_day(today - 1))
            }
            _ => on_day(today),
        }
    }
}

fn weekday(days_since_epoch: i64) -> Day {
    // 1 January 1970 was a Thursday.
    [
        Day::Thu,
        Day::Fri,
        Day::Sat,
        Day::Sun,
        Day::Mon,
        Day::Tue,
        Day::Wed,
    ][days_since_epoch.rem_euclid(7) as usize]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn policy(rules: Value) -> Policy {
        Policy::read(&json!({
            "format": 1, "servers": {"player": true, "staff": true}, "rules": rules,
        }))
        .unwrap()
    }

    fn call<'a>(tool: &'a str, arguments: Option<&'a Map<String, Value>>) -> Call<'a> {
        Call {
            server: Server::Player,
            roles: &[],
            universe_id: 1,
            user_id: 7,
            client: Some("Example"),
            tool,
            arguments,
            now_unix: 0,
        }
    }

    fn effect(policy: &Policy, call: &Call<'_>) -> Effect {
        policy.decide(call).effect
    }

    #[test]
    fn deny_beats_approval_beats_allow_and_silence_denies() {
        let rules = policy(json!([
            {"id": "all", "effect": "allow", "tools": ["get_*"]},
            {"id": "ask", "effect": "needsApproval", "tools": ["get_a", "get_b"]},
            {"id": "never", "effect": "deny", "tools": ["get_b"]},
            {"id": "off", "effect": "deny", "tools": ["get_c"], "enabled": false},
        ]));
        for (tool, expected, rule) in [
            ("get_a", Effect::NeedsApproval, Some("ask")),
            ("get_b", Effect::Deny, Some("never")),
            ("get_c", Effect::Allow, Some("all")),
            ("put_a", Effect::Deny, None),
        ] {
            let decision = rules.decide(&call(tool, None));
            assert_eq!(
                (decision.effect, decision.rule.as_deref()),
                (expected, rule)
            );
        }
        let mut off = rules.clone();
        off.servers.player = false;
        assert_eq!(off.decide(&call("get_c", None)).reason, Reason::ServerOff);
        assert_eq!(
            effect(&Policy::closed(), &call("get_c", None)),
            Effect::Deny
        );
    }

    #[test]
    fn a_person_is_an_account_in_a_universe() {
        let rules = policy(json!([
            {"id": "one", "effect": "allow", "people": [{"universeId": 1, "userId": 7}]},
        ]));
        let mut asked = call("x", None);
        assert_eq!(effect(&rules, &asked), Effect::Allow);
        asked.universe_id = 2;
        assert_eq!(effect(&rules, &asked), Effect::Deny);
    }

    #[test]
    fn roles_clients_universes_and_servers_narrow() {
        let rules = policy(json!([{
            "id": "narrow", "effect": "allow", "servers": ["staff"], "roles": ["mod"],
            "clients": ["example"], "universes": [1],
        }]));
        let roles = ["mod".to_string()];
        let good = Call {
            server: Server::Staff,
            roles: &roles,
            ..call("x", None)
        };
        assert_eq!(effect(&rules, &good), Effect::Allow);
        for bad in [
            Call {
                server: Server::Player,
                ..good
            },
            Call { roles: &[], ..good },
            Call {
                client: None,
                ..good
            },
            Call {
                universe_id: 2,
                ..good
            },
        ] {
            assert_eq!(effect(&rules, &bad), Effect::Deny);
        }
    }

    #[test]
    fn missing_or_odd_arguments_count_against_the_caller() {
        let limits = json!([{"name": "limit", "max": 10}]);
        let allow = policy(json!([{"id": "a", "effect": "allow", "arguments": limits}]));
        let deny = policy(json!([
            {"id": "all", "effect": "allow"},
            {"id": "d", "effect": "deny", "arguments": limits},
        ]));
        for (arguments, allowed, escaped) in [
            (json!({"limit": 10}), true, false),
            (json!({"limit": 11}), false, true),
            (json!({"limit": "11"}), false, false),
            (json!({"limit": null}), false, false),
            (json!({}), false, false),
        ] {
            let arguments = arguments.as_object().unwrap();
            let asked = call("x", Some(arguments));
            assert_eq!(effect(&allow, &asked) == Effect::Allow, allowed);
            assert_eq!(effect(&deny, &asked) == Effect::Allow, escaped);
        }
        // Without arguments the question is whether any could pass.
        assert_eq!(effect(&allow, &call("x", None)), Effect::Allow);
        assert_eq!(effect(&deny, &call("x", None)), Effect::Allow);
    }

    #[test]
    fn windows_follow_utc_days_and_cross_midnight() {
        let window = |value: Value| serde_json::from_value::<TimeWindow>(value).unwrap();
        // Friday, 2 January 1970.
        let friday = DAY;
        let night = window(json!({"days": ["fri"], "from": "22:00", "until": "02:00"}));
        assert!(!night.holds(friday + 21 * 3_600));
        assert!(night.holds(friday + 22 * 3_600));
        assert!(night.holds(friday + DAY + 3_600));
        assert!(!night.holds(friday + DAY + 2 * 3_600));
        assert!(!night.holds(friday + 3_600));
        let office = window(json!({"from": "09:00", "until": "17:00"}));
        assert!(office.holds(9 * 3_600) && !office.holds(17 * 3_600));
        let dated = window(json!({"notBeforeUnix": 10, "notAfterUnix": 20}));
        assert!(!dated.holds(9) && dated.holds(10) && !dated.holds(20));
    }

    #[test]
    fn a_broken_document_is_not_used() {
        for rule in [
            json!({"id": "a", "effect": "allow", "surprise": 1}),
            json!({"id": "A", "effect": "allow"}),
            json!({"id": "a", "effect": "allow", "tools": ["a*b"]}),
            json!({"id": "a", "effect": "allow", "time": {"from": "9:00", "until": "10:00"}}),
            json!({"id": "a", "effect": "allow", "time": {"from": "09:00"}}),
            json!({"id": "a", "effect": "deny", "rates": [{"calls": 1, "seconds": 1}]}),
            json!({"id": "a", "effect": "allow", "rates": [{"calls": 0, "seconds": 1}]}),
            json!({"id": "a", "effect": "allow", "arguments": [{"name": "x"}]}),
        ] {
            let document = json!({
                "format": 1, "servers": {"player": true, "staff": true}, "rules": [rule],
            });
            assert!(Policy::read(&document).is_err(), "{document}");
        }
        let twice = json!({"format": 1, "servers": {"player": true, "staff": true}, "rules": [
            {"id": "a", "effect": "allow"}, {"id": "a", "effect": "deny"},
        ]});
        assert!(Policy::read(&twice).is_err());
    }
}
