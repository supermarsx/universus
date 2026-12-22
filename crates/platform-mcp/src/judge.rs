//! Whether a call goes ahead, and why.

use std::collections::BTreeSet;

use platform_auth::Permission;
use platform_policy::{Call, Effect, Limit, Policy, RateLimiter, RatePer, Reason, Receipt};
use serde_json::{Map, Value};

use crate::Tool;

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
    /// `rule`, `no_rule`, `server_off`, `scope`, `permission`, `arguments` or
    /// `rate`.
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

    pub fn decision(&self) -> &'static str {
        match self.effect {
            Effect::Allow => "allow",
            Effect::Deny => "deny",
            Effect::NeedsApproval => "needs_approval",
        }
    }
}

/// Everything but the rates. Without arguments: whether to list the tool.
fn weigh(
    policy: &Policy,
    tool: &Tool,
    caller: &Caller,
    arguments: Option<&Map<String, Value>>,
    now_unix: i64,
) -> (Verdict, Vec<(String, Limit)>) {
    let decision = policy.decide(&Call {
        server: tool.server,
        roles: &caller.roles,
        universe_id: caller.universe_id,
        user_id: caller.user_id,
        client: caller.client.as_deref(),
        tool: tool.name,
        arguments,
        now_unix,
    });
    // The policy narrows, it never gives: these two hold whatever it says.
    if decision.reason != Reason::ServerOff {
        if !caller.scopes.contains(tool.scope) {
            return (Verdict::refused("scope"), Vec::new());
        }
        if tool
            .permission
            .is_some_and(|needed: Permission| !needed.granted_by(&caller.permissions))
        {
            return (Verdict::refused("permission"), Vec::new());
        }
    }
    // Somebody who may not call the tool does not learn about its arguments.
    if decision.effect == Effect::Allow {
        if let Some(problem) = arguments.and_then(|arguments| tool.target(arguments).err()) {
            let verdict = Verdict {
                problem: Some(problem),
                ..Verdict::refused("arguments")
            };
            return (verdict, Vec::new());
        }
    }
    let rule = decision.rule.clone().unwrap_or_default();
    let rates = decision
        .rates
        .iter()
        .enumerate()
        .map(|(index, rate)| {
            let who = match rate.per {
                RatePer::Person => format!("{}:{}", caller.universe_id, caller.user_id),
                // Token numbers repeat between shards too.
                RatePer::Token => format!(
                    "{}:token:{}",
                    caller.universe_id,
                    caller.token_id.unwrap_or_default()
                ),
                RatePer::Everyone => "everyone".to_string(),
            };
            (
                format!("mcp:{}:{rule}:{index}:{who}", tool.server.as_str()),
                Limit {
                    calls: rate.calls,
                    seconds: rate.seconds,
                },
            )
        })
        .collect();
    (
        Verdict {
            effect: decision.effect,
            reason: decision.reason.as_str(),
            rule: decision.rule,
            problem: None,
            retry_after: None,
        },
        rates,
    )
}

/// Whether the tool belongs in the caller's list: if some call could be allowed
/// now. A rate that is used up does not hide it.
pub fn is_listed(policy: &Policy, tool: &Tool, caller: &Caller, now_unix: i64) -> bool {
    weigh(policy, tool, caller, None, now_unix).0.allowed()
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
    let (verdict, rates) = weigh(policy, tool, caller, Some(arguments), now_unix);
    if !verdict.allowed() {
        return verdict;
    }
    match limiter.would_refuse(&rates).await {
        None => verdict,
        Some(retry_after) => used_up(verdict, retry_after),
    }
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
    let (verdict, rates) = weigh(policy, tool, caller, Some(arguments), now_unix);
    if !verdict.allowed() {
        return (verdict, Vec::new());
    }
    match limiter.take_all(&rates).await {
        Ok(receipts) => (verdict, receipts),
        Err(retry_after) => (used_up(verdict, retry_after), Vec::new()),
    }
}

fn used_up(verdict: Verdict, retry_after: u64) -> Verdict {
    Verdict {
        effect: Effect::Deny,
        reason: "rate",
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
}
