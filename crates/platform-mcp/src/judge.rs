//! Whether a call goes ahead, and why.

use std::collections::BTreeSet;

use platform_auth::Permission;
use platform_policy::{
    Call, Effect, Limit, Policy, RateLimiter, RatePer, Reason, Receipt, Spending, Taken,
};
use serde_json::{Map, Value};

use crate::Tool;

/// Shared by the two servers, every tool, and all tokens of this account.
/// Separate from editable policy rules so changing a rule never resets them.
pub const ACTIONS_PER_MINUTE: u32 = 120;
pub const WRITES_PER_MINUTE: u32 = 20;

/// A caller as far as the decision goes.
#[derive(Debug, Clone)]
pub struct Caller {
    pub universe_id: i64,
    pub user_id: i64,
    /// `None` only in a test of the policy without a token.
    pub token_id: Option<i64>,
    /// `player`, or the staff roles held now.
    pub roles: Vec<String>,
    pub scopes: BTreeSet<String>,
    /// The staff permissions held now, in at least one universe.
    pub permissions: Vec<String>,
    pub client: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub effect: Effect,
    /// `rule`, `no_rule`, `server_off`, `scope`, `permission`, `arguments`,
    /// `approval_impossible`, `rate` or `budget`.
    pub reason: &'static str,
    pub rule: Option<String>,
    /// What is wrong with the arguments.
    pub problem: Option<String>,
    /// Seconds, if a rate is used up.
    pub retry_after: Option<u64>,
}

impl Verdict {
    fn refused(reason: &'static str) -> Self {
        Self {
            effect: Effect::Deny,
            reason,
            rule: None,
            problem: None,
            retry_after: None,
        }
    }

    pub fn allowed(&self) -> bool {
        self.effect == Effect::Allow
    }

    /// Whether a person has to approve the call first.
    pub fn waits(&self) -> bool {
        self.effect == Effect::NeedsApproval
    }

    pub fn decision(&self) -> &'static str {
        match self.effect {
            Effect::Allow => "allow",
            Effect::Deny => "deny",
            Effect::NeedsApproval => "needs_approval",
        }
    }
}

/// What a call counts against once it goes ahead.
#[derive(Default)]
struct Counts {
    rates: Vec<(String, Limit)>,
    budgets: Vec<Spending>,
}

/// Everything but the rates and budgets. Without arguments: whether to list the
/// tool.
fn weigh(
    policy: &Policy,
    tool: &Tool,
    caller: &Caller,
    arguments: Option<&Map<String, Value>>,
    now_unix: i64,
) -> (Verdict, Counts) {
    let refused = |verdict| (verdict, Counts::default());
    let seen = arguments.map(|arguments| tool.arguments_for_rules(arguments));
    let mut decision = policy.decide(&Call {
        server: tool.server,
        roles: &caller.roles,
        universe_id: caller.universe_id,
        user_id: caller.user_id,
        client: caller.client.as_deref(),
        tool: tool.name,
        arguments: seen.as_ref(),
        now_unix,
    });
    // The policy narrows, it never gives: these two hold whatever it says.
    if decision.reason != Reason::ServerOff {
        let individual = tool.server == platform_policy::Server::Player
            && caller.scopes.contains(&format!("tool:{}", tool.name));
        if !caller.scopes.contains(tool.scope) && !individual {
            return refused(Verdict::refused("scope"));
        }
        if tool
            .permission
            .is_some_and(|needed: Permission| !needed.granted_by(&caller.permissions))
        {
            return refused(Verdict::refused("permission"));
        }
    }
    match decision.effect {
        // No rule can let such a tool act without a second person.
        Effect::Allow if tool.approval => decision.effect = Effect::NeedsApproval,
        Effect::NeedsApproval if !tool.approvable() => {
            return refused(Verdict {
                rule: decision.rule,
                ..Verdict::refused("approval_impossible")
            })
        }
        _ => {}
    }
    // Somebody who may not call the tool does not learn about its arguments.
    if decision.effect != Effect::Deny {
        if let Some(problem) =
            arguments.and_then(|arguments| tool.request(arguments, caller.user_id).err())
        {
            return refused(Verdict {
                problem: Some(problem),
                ..Verdict::refused("arguments")
            });
        }
    }
    let rule = decision.rule.clone().unwrap_or_default();
    let key = |per: RatePer, what: String| {
        let who = match per {
            RatePer::Person => format!("{}:{}", caller.universe_id, caller.user_id),
            // Token numbers repeat between shards too.
            RatePer::Token => format!(
                "{}:token:{}",
                caller.universe_id,
                caller.token_id.unwrap_or_default()
            ),
            RatePer::Everyone => "everyone".to_string(),
        };
        format!("mcp:{}:{rule}:{what}:{who}", tool.server.as_str())
    };
    let mut counts = Counts {
        rates: decision
            .rates
            .iter()
            .enumerate()
            .map(|(index, rate)| {
                let limit = Limit {
                    calls: rate.calls,
                    seconds: rate.seconds,
                };
                (key(rate.per, index.to_string()), limit)
            })
            .collect(),
        budgets: Vec::new(),
    };
    if arguments.is_some() && decision.effect != Effect::Deny {
        let account_limit = |kind: &str, calls| {
            (
                format!(
                    "mcp:account:{kind}:{}:{}",
                    caller.universe_id, caller.user_id
                ),
                Limit { calls, seconds: 60 },
            )
        };
        counts
            .rates
            .push(account_limit("actions", ACTIONS_PER_MINUTE));
        if tool.writes || tool.marks {
            counts
                .rates
                .push(account_limit("writes", WRITES_PER_MINUTE));
        }
    }
    for (index, budget) in decision.budgets.iter().enumerate() {
        let Some(arguments) = arguments else {
            break;
        };
        // What cannot be counted, or is too much for any day, does not pass.
        let amount = tool.measure(budget.measure, arguments);
        let Some(amount) = amount.filter(|amount| *amount <= budget.amount) else {
            return refused(Verdict {
                rule: decision.rule,
                ..Verdict::refused("budget")
            });
        };
        if amount > 0 {
            counts.budgets.push(Spending {
                key: key(budget.per, format!("budget{index}")),
                amount,
                most: budget.amount,
                seconds: budget.seconds,
            });
        }
    }
    (
        Verdict {
            effect: decision.effect,
            reason: decision.reason.as_str(),
            rule: decision.rule,
            problem: None,
            retry_after: None,
        },
        counts,
    )
}

/// Whether the tool belongs in the caller's list: if some call could be allowed
/// now, or be put before a person. What is used up does not hide it.
pub fn is_listed(policy: &Policy, tool: &Tool, caller: &Caller, now_unix: i64) -> bool {
    weigh(policy, tool, caller, None, now_unix).0.effect != Effect::Deny
}

/// The verdict without rates and budgets: for a call that was counted before
/// and is only repeated or approved now.
pub fn judge_again(
    policy: &Policy,
    tool: &Tool,
    caller: &Caller,
    arguments: &Map<String, Value>,
    now_unix: i64,
) -> Verdict {
    weigh(policy, tool, caller, Some(arguments), now_unix).0
}

/// What would happen to a call, without counting it.
pub async fn test_call(
    policy: &Policy,
    limiter: &RateLimiter,
    tool: &Tool,
    caller: &Caller,
    arguments: &Map<String, Value>,
    now_unix: i64,
) -> Verdict {
    let (verdict, counts) = weigh(policy, tool, caller, Some(arguments), now_unix);
    if verdict.effect == Effect::Deny {
        return verdict;
    }
    if let Some(retry_after) = limiter.would_refuse(&counts.rates).await {
        return used_up(verdict, "rate", retry_after);
    }
    for spending in &counts.budgets {
        if let Some(retry_after) = limiter.would_refuse_to_spend(spending).await {
            return used_up(verdict, "budget", retry_after);
        }
    }
    verdict
}

/// The same for a real call, which counts. Give the receipts back if it turns
/// out that nothing could be done.
pub async fn judge_call(
    policy: &Policy,
    limiter: &RateLimiter,
    tool: &Tool,
    caller: &Caller,
    arguments: &Map<String, Value>,
    now_unix: i64,
) -> (Verdict, Vec<Receipt>) {
    let (verdict, counts) = weigh(policy, tool, caller, Some(arguments), now_unix);
    if verdict.effect == Effect::Deny {
        return (verdict, Vec::new());
    }
    let mut receipts = match limiter.take_all(&counts.rates).await {
        Ok(receipts) => receipts,
        Err(retry_after) => return (used_up(verdict, "rate", retry_after), Vec::new()),
    };
    for spending in &counts.budgets {
        match limiter.spend(spending).await {
            Taken::Granted(receipt) => receipts.push(receipt),
            Taken::Refused { retry_after } => {
                limiter.give_back(receipts).await;
                return (used_up(verdict, "budget", retry_after), Vec::new());
            }
        }
    }
    (verdict, receipts)
}

fn used_up(verdict: Verdict, reason: &'static str, retry_after: u64) -> Verdict {
    Verdict {
        effect: Effect::Deny,
        reason,
        retry_after: Some(retry_after),
        ..verdict
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::find_tool;
    use platform_policy::Server;

    fn staff(permissions: &[&str], scopes: &[&str]) -> Caller {
        Caller {
            universe_id: 1,
            user_id: 7,
            token_id: Some(3),
            roles: vec!["mod".to_string()],
            scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
            permissions: permissions.iter().map(|name| name.to_string()).collect(),
            client: None,
        }
    }

    #[tokio::test]
    async fn neither_a_rule_nor_a_scope_replaces_a_permission() {
        let policy = Policy::read(&json!({
            "format": 1, "servers": {"player": true, "staff": true},
            "rules": [{"id": "all", "effect": "allow", "rates": [{"calls": 1, "seconds": 60}]}],
        }))
        .unwrap();
        let tool = find_tool(Server::Staff, "list_cases").unwrap();
        let limiter = RateLimiter::local();
        let none = Map::new();
        for (caller, reason) in [
            (staff(&["*"], &[]), "scope"),
            (staff(&["user:read"], &["cases:read"]), "permission"),
        ] {
            assert!(!is_listed(&policy, tool, &caller, 0));
            let real = judge_call(&policy, &limiter, tool, &caller, &none, 0)
                .await
                .0;
            assert_eq!(real.reason, reason);
            assert_eq!(
                test_call(&policy, &limiter, tool, &caller, &none, 0).await,
                real
            );
        }
        let caller = staff(&["reports:read"], &["cases:read"]);
        for _ in 0..3 {
            // Testing uses nothing up.
            assert!(test_call(&policy, &limiter, tool, &caller, &none, 0)
                .await
                .allowed());
        }
        assert!(judge_call(&policy, &limiter, tool, &caller, &none, 0)
            .await
            .0
            .allowed());
        let tested = test_call(&policy, &limiter, tool, &caller, &none, 0).await;
        let real = judge_call(&policy, &limiter, tool, &caller, &none, 0)
            .await
            .0;
        assert_eq!(tested, real);
        assert_eq!((real.reason, real.rule.as_deref()), ("rate", Some("all")));
        assert!(is_listed(&policy, tool, &caller, 0));
    }

    fn player(scopes: &[&str]) -> Caller {
        Caller {
            roles: vec!["player".to_string()],
            permissions: Vec::new(),
            ..staff(&[], scopes)
        }
    }

    #[tokio::test]
    async fn one_player_tool_cannot_grant_its_siblings_or_staff_tools() {
        let policy = Policy::read(&json!({
            "format": 1, "servers": {"player": true, "staff": true},
            "rules": [{"id": "all", "effect": "allow"}],
        }))
        .unwrap();
        let caller = player(&["tool:list_planets"]);
        let limiter = RateLimiter::local();
        for (name, allowed) in [("list_planets", true), ("get_vacation", false)] {
            let tool = find_tool(Server::Player, name).unwrap();
            assert_eq!(is_listed(&policy, tool, &caller, 0), allowed);
            assert_eq!(
                judge_call(&policy, &limiter, tool, &caller, &Map::new(), 0)
                    .await
                    .0
                    .allowed(),
                allowed
            );
        }
        assert!(!is_listed(
            &policy,
            find_tool(Server::Staff, "list_cases").unwrap(),
            &staff(&["*"], &["tool:list_cases"]),
            0
        ));
    }

    fn fleet(ships: Value, cargo: i64) -> Map<String, Value> {
        let fleet = json!({
            "commandId": "command-1", "mission": "transport", "planetId": 1, "target": "planet",
            "galaxy": 1, "system": 1, "position": 1, "ships": ships, "metal": cargo,
        });
        fleet.as_object().unwrap().clone()
    }

    #[tokio::test]
    async fn account_limits_span_tokens_and_tools_but_not_other_universes() {
        let policy = Policy::read(&json!({
            "format": 1, "servers": {"player": true, "staff": true},
            "rules": [{"id": "all", "effect": "allow"}]
        }))
        .unwrap();
        let limiter = RateLimiter::local();
        let mut caller = player(&["fleet:write", "empire:read"]);
        let send = find_tool(Server::Player, "send_fleet").unwrap();
        let args = fleet(json!({"small_cargo": 1}), 0);
        let planets = find_tool(Server::Player, "list_planets").unwrap();
        for _ in 0..20 {
            let verdict = judge_call(&policy, &limiter, send, &caller, &args, 0)
                .await
                .0;
            assert!(verdict.allowed(), "{verdict:?}");
        }
        caller.token_id = Some(999);
        let preview = test_call(&policy, &limiter, send, &caller, &args, 0).await;
        assert_eq!(preview.reason, "rate");
        assert_eq!(
            preview,
            judge_call(&policy, &limiter, send, &caller, &args, 0)
                .await
                .0
        );
        // A refused write has not taken a read slot.
        for _ in 0..100 {
            assert!(
                judge_call(&policy, &limiter, planets, &caller, &Map::new(), 0)
                    .await
                    .0
                    .allowed()
            );
        }
        let verdict = judge_call(&policy, &limiter, planets, &caller, &Map::new(), 0)
            .await
            .0;
        assert_eq!(verdict.reason, "rate");
        assert!(matches!(verdict.retry_after, Some(1..=60)));
        caller.universe_id += 1;
        assert!(judge_call(&policy, &limiter, send, &caller, &args, 0)
            .await
            .0
            .allowed());
    }

    #[tokio::test]
    async fn rules_know_what_a_call_moves() {
        let policy = Policy::read(&json!({
            "format": 1, "servers": {"player": true, "staff": true},
            "rules": [
                {"id": "small", "effect": "allow", "servers": ["player"],
                 "arguments": [{"name": "total.ships", "max": 10},
                               {"name": "ships.deathstar", "max": 0}],
                 "budgets": [{"measure": "ships", "amount": 15, "seconds": 60},
                             {"measure": "value", "amount": 100_000, "seconds": 60}]},
            ],
        }))
        .unwrap();
        let limiter = RateLimiter::local();
        let caller = player(&["fleet:write", "empire:write"]);
        let send = find_tool(Server::Player, "send_fleet").unwrap();
        for (ships, cargo, reason) in [
            (json!({"small_cargo": 11}), 0, "no_rule"),
            (json!({"small_cargo": 6, "large_cargo": 5}), 0, "no_rule"),
            (json!({"deathstar": 1}), 0, "no_rule"),
            (json!({"no_such_ship": 1}), 0, "no_rule"),
            // Ten small transporters cost 40,000.
            (json!({"small_cargo": 10}), 60_001, "budget"),
            (json!({"small_cargo": 10}), 60_000, "rule"),
            // Five more ships fit into the day, but not six.
            (json!({"espionage_probe": 1}), 0, "budget"),
        ] {
            let arguments = fleet(ships, cargo);
            let tested = test_call(&policy, &limiter, send, &caller, &arguments, 0).await;
            let real = judge_call(&policy, &limiter, send, &caller, &arguments, 0)
                .await
                .0;
            assert_eq!(tested, real);
            assert_eq!(real.reason, reason, "{arguments:?}");
        }
        // The price of a building is not in the arguments, so it cannot pass.
        let build = find_tool(Server::Player, "build_building").unwrap();
        let arguments = json!({"commandId": "command-2", "planetId": 1,
                               "buildingType": "metal_mine"});
        let verdict = test_call(
            &policy,
            &limiter,
            build,
            &caller,
            arguments.as_object().unwrap(),
            0,
        )
        .await;
        assert_eq!((verdict.reason, verdict.retry_after), ("budget", None));
    }

    #[test]
    fn no_rule_lets_a_destructive_tool_act_at_once() {
        let policy = |effect: &str| {
            Policy::read(&json!({
                "format": 1, "servers": {"player": true, "staff": true},
                "rules": [{"id": "all", "effect": effect}],
            }))
            .unwrap()
        };
        let scopes: Vec<_> = [Server::Player, Server::Staff]
            .into_iter()
            .flat_map(crate::scopes)
            .map(|(scope, _)| *scope)
            .collect();
        let caller = staff(&["*"], &scopes);
        for tool in crate::all_tools() {
            let allowed = weigh(&policy("allow"), tool, &caller, None, 0).0;
            assert_eq!(allowed.waits(), tool.approval, "{}", tool.name);
            assert_eq!(allowed.allowed(), !tool.approval, "{}", tool.name);
            let asked = weigh(&policy("needsApproval"), tool, &caller, None, 0).0;
            assert_eq!(asked.waits(), tool.approvable(), "{}", tool.name);
            assert!(!asked.allowed());
            let denied = weigh(&policy("deny"), tool, &caller, None, 0).0;
            assert_eq!(denied.effect, Effect::Deny);
        }
    }
}
