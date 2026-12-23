//! On which shard an assistant of the staff changes something.
//!
//! The tools name no shard. A number that two shards know is never guessed at,
//! and neither is one while a shard does not answer.

use std::sync::Arc;

use platform_db::{DirectoryError, McpApproval, McpTarget, Shard, ShardRouter};
use platform_mcp::{Place, Tool};
use serde_json::{Map, Value};

/// Why nobody can say where a change belongs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoPlace {
    /// Two shards have something with this number.
    Ambiguous,
    /// The universe is on its way to another shard.
    Moving,
    /// The universe is gone.
    Gone,
    Unavailable(String),
}

impl NoPlace {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Ambiguous => "number_on_two_shards",
            Self::Moving => "universe_moving",
            Self::Gone => "not_found",
            Self::Unavailable(_) => "shard_unavailable",
        }
    }

    /// Whether the same question may have an answer later.
    pub fn may_pass(&self) -> bool {
        matches!(self, Self::Moving | Self::Unavailable(_))
    }
}

impl From<DirectoryError> for NoPlace {
    fn from(cause: DirectoryError) -> Self {
        match cause {
            DirectoryError::Moving => Self::Moving,
            other => Self::Unavailable(other.to_string()),
        }
    }
}

/// Changed on the first shard, which the others copy.
const FOR_ALL_SHARDS: &[&str] = &["/api/admin/settings", "/api/admin/status/incidents"];

fn is_for_all_shards(tool: &Tool) -> bool {
    FOR_ALL_SHARDS
        .iter()
        .any(|prefix| tool.route.starts_with(prefix))
}

/// What a change is about: the table with its number.
fn target_table(route: &str) -> Option<McpTarget> {
    let of = |prefix: &str| route.starts_with(prefix);
    Some(match route {
        _ if of("/api/admin/users/:id") => McpTarget::Player,
        _ if of("/api/admin/planets/:id") => McpTarget::Planet,
        _ if of("/api/admin/fleets/:id") => McpTarget::Fleet,
        _ if of("/api/admin/chat/lines/:id") => McpTarget::ChatLine,
        _ if of("/api/admin/cases/:id") => McpTarget::Case,
        _ if of("/api/admin/anticheat/findings/:id") => McpTarget::Finding,
        _ if of("/api/admin/anticheat/appeals/:id") => McpTarget::Appeal,
        _ if of("/api/admin/bots/:id") => McpTarget::Bot,
        _ => return None,
    })
}

fn at_home(router: &ShardRouter, home_shard_id: &str) -> Result<Arc<Shard>, NoPlace> {
    router
        .shard(home_shard_id)
        .cloned()
        .ok_or_else(|| NoPlace::Unavailable(format!("shard {home_shard_id} is not configured")))
}

/// The shard of a new call. What nobody knows is asked for at home, where the
/// route says that it does not exist.
pub async fn place_of_call(
    router: &ShardRouter,
    home_shard_id: &str,
    tool: &Tool,
    arguments: &Map<String, Value>,
) -> Result<Arc<Shard>, NoPlace> {
    if let Some(only) = router.only_shard() {
        return Ok(only.clone());
    }
    if is_for_all_shards(tool) {
        return Ok(router.first_shard().clone());
    }
    if let Some(universe_id) = arguments.get("universeId").and_then(Value::as_i64) {
        return match router.shard_of_universe(universe_id).await? {
            Some(shard) => Ok(shard),
            None => at_home(router, home_shard_id),
        };
    }
    let number = tool
        .params
        .iter()
        .find(|param| matches!(param.place, Place::Path(_)))
        .and_then(|param| arguments.get(param.name))
        .and_then(Value::as_i64);
    let (Some(target), Some(number)) = (target_table(tool.route), number) else {
        return at_home(router, home_shard_id);
    };
    let mut found: Option<Arc<Shard>> = None;
    for shard in router.shards() {
        router.usable(shard).await?;
        match shard.database().has_mcp_target(target, number).await {
            Ok(true) if found.is_some() => return Err(NoPlace::Ambiguous),
            Ok(true) => found = Some(shard.clone()),
            Ok(false) => {}
            Err(cause) => {
                shard.suspect().await;
                return Err(NoPlace::Unavailable(cause.to_string()));
            }
        }
    }
    match found {
        Some(shard) => Ok(shard),
        None => at_home(router, home_shard_id),
    }
}

/// The shard of a request that was made before. Its universe says where that is
/// now, whatever other shard knows the same number.
pub async fn place_of_request(
    router: &ShardRouter,
    home_shard_id: &str,
    tool: &Tool,
    approval: &McpApproval,
) -> Result<Arc<Shard>, NoPlace> {
    if let Some(only) = router.only_shard() {
        return Ok(only.clone());
    }
    if is_for_all_shards(tool) {
        return Ok(router.first_shard().clone());
    }
    match approval.universe_id {
        Some(universe_id) => router
            .shard_of_universe_now(universe_id)
            .await?
            .ok_or(NoPlace::Gone),
        // Such as a new universe.
        None => at_home(router, home_shard_id),
    }
}

/// The name of that shard for a page, and whether it answers, as far as is known.
pub fn named_place(
    router: &ShardRouter,
    home_shard_id: &str,
    tool: Option<&Tool>,
    approval: &McpApproval,
) -> (Option<String>, bool) {
    let name = match (&approval.elsewhere, approval.universe_id) {
        (Some(change), _) => Some(change.target_shard_id.clone()),
        (None, _) if tool.is_some_and(is_for_all_shards) => {
            Some(router.first_shard().shard_id().to_string())
        }
        (None, Some(universe_id)) => router.last_shard_of_universe(universe_id),
        (None, None) => Some(home_shard_id.to_string()),
    };
    let answers = name
        .as_deref()
        .and_then(|name| router.shard(name))
        .is_some_and(|shard| !shard.is_down());
    (name, answers)
}

#[cfg(test)]
mod tests {
    use platform_policy::Server;

    use super::*;

    /// Otherwise a new tool could change something on the wrong shard.
    #[test]
    fn the_place_of_every_staff_change_is_known() {
        for tool in platform_mcp::tools_of(Server::Staff).filter(|tool| tool.writes) {
            let known = is_for_all_shards(tool)
                || tool.params.iter().any(|param| param.name == "universeId")
                || target_table(tool.route).is_some()
                // A new universe is made on the shard of the account.
                || tool.name == "create_universe";
            assert!(known, "{}", tool.name);
        }
    }
}
