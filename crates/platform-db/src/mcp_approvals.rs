//! Requests of staff assistants that wait for a second person (MCP-011).
//!
//! Asking stores the request and does nothing else. The admin API sends an
//! approved one through the route of the tool with [`StaffActor::approved`];
//! [`crate::StaffAction`] then checks both people, and marks the request as
//! done in the transaction of the change itself.

use platform_auth::Permission;
use serde_json::{json, Value};

use crate::{
    Database, StaffAction, StaffActionSpec, StaffActor, StaffError, StaffScope, StaffTarget,
};

/// One person cannot fill the list for everybody else.
const WAITING_AT_ONCE: i64 = 20;
/// Together with the account number: one person asks for one thing at a time.
const ASKING_LOCK: i32 = 761_488;

const COLUMNS: &str = "approval.id, approval.universe_id, approval.user_id,
    asked.username::TEXT AS username, approval.token_id, approval.client,
    approval.client_address, approval.tool, approval.permission, approval.command_id,
    approval.arguments,
    CASE WHEN approval.status = 'waiting' AND approval.expires_at <= now() THEN 'expired'
         ELSE approval.status END AS status,
    EXTRACT(EPOCH FROM approval.created_at)::BIGINT AS created_at,
    EXTRACT(EPOCH FROM approval.expires_at)::BIGINT AS expires_at,
    approval.decided_by, decided.username::TEXT AS decided_by_name,
    EXTRACT(EPOCH FROM approval.decided_at)::BIGINT AS decided_at,
    approval.decision_reason, approval.outcome, approval.answer";
const TABLES: &str = "mcp_approvals AS approval
    LEFT JOIN users AS asked ON asked.id = approval.user_id
    LEFT JOIN users AS decided ON decided.id = approval.decided_by";

#[derive(Debug, Clone, PartialEq)]
pub struct McpApprovalInput {
    /// Where the change takes effect, if in one universe.
    pub universe_id: Option<i64>,
    pub user_id: i32,
    pub token_id: i64,
    pub client: Option<String>,
    pub address: Option<String>,
    pub tool: String,
    /// The permission of the tool, for the list on the admin site.
    pub permission: &'static str,
    pub command_id: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct McpApproval {
    pub id: i64,
    pub universe_id: Option<i64>,
    pub user_id: i32,
    pub username: Option<String>,
    pub token_id: Option<i64>,
    pub client: Option<String>,
    pub address: Option<String>,
    pub tool: String,
    pub permission: String,
    pub command_id: String,
    pub arguments: Value,
    /// `waiting`, `done`, `failed`, `refused`, `stopped` or `expired`.
    pub status: String,
    pub created_at_unix: i64,
    pub expires_at_unix: i64,
    pub decided_by: Option<i32>,
    pub decided_by_name: Option<String>,
    pub decided_at_unix: Option<i64>,
    pub decision_reason: Option<String>,
    pub outcome: Option<String>,
    pub answer: Option<Value>,
}

fn read(row: &tokio_postgres::Row) -> McpApproval {
    McpApproval {
        id: row.get("id"),
        universe_id: row.get("universe_id"),
        user_id: row.get("user_id"),
        username: row.get("username"),
        token_id: row.get("token_id"),
        client: row.get("client"),
        address: row.get("client_address"),
        tool: row.get("tool"),
        permission: row.get("permission"),
        command_id: row.get("command_id"),
        arguments: row.get("arguments"),
        status: row.get("status"),
        created_at_unix: row.get("created_at"),
        expires_at_unix: row.get("expires_at"),
        decided_by: row.get("decided_by"),
        decided_by_name: row.get("decided_by_name"),
        decided_at_unix: row.get("decided_at"),
        decision_reason: row.get("decision_reason"),
        outcome: row.get("outcome"),
        answer: row.get("answer"),
    }
}

#[derive(Debug, Clone, Default)]
pub struct McpApprovalFilter {
    pub status: Option<String>,
    /// Only what this person asked for.
    pub user_id: Option<i32>,
    pub before_id: Option<i64>,
    pub limit: i64,
}

/// How a request ended without being done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpApprovalEnd {
    /// The game refused the change.
    Failed,
    /// The person who asked may not do it any more.
    Stopped,
}

/// What a change by an assistant of the staff is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpTarget {
    Player,
    Planet,
    Fleet,
    ChatLine,
    Case,
    Finding,
    Appeal,
    Bot,
}

impl Database {
    /// Whether this database has the target with that number. The entry that
    /// stands for a person of another shard is not one.
    pub async fn has_mcp_target(&self, target: McpTarget, id: i64) -> Result<bool, StaffError> {
        let question = match target {
            McpTarget::Player => {
                "SELECT EXISTS (SELECT 1 FROM users WHERE universe_id <> 0 AND id = $1::BIGINT)"
            }
            McpTarget::Planet => "SELECT EXISTS (SELECT 1 FROM planets WHERE id = $1::BIGINT)",
            McpTarget::Fleet => "SELECT EXISTS (SELECT 1 FROM fleets WHERE id = $1::BIGINT)",
            McpTarget::ChatLine => {
                "SELECT EXISTS (SELECT 1 FROM chat_messages WHERE id = $1::BIGINT)"
            }
            McpTarget::Case => {
                "SELECT EXISTS (SELECT 1 FROM moderation_cases WHERE id = $1::BIGINT)"
            }
            McpTarget::Finding => {
                "SELECT EXISTS (SELECT 1 FROM antiabuse_findings WHERE id = $1::BIGINT)"
            }
            McpTarget::Appeal => "SELECT EXISTS (SELECT 1 FROM ban_appeals WHERE id = $1::BIGINT)",
            McpTarget::Bot => "SELECT EXISTS (SELECT 1 FROM bots WHERE user_id = $1::BIGINT)",
        };
        let client = self.pool.get().await?;
        Ok(client.query_one(question, &[&id]).await?.get(0))
    }

    /// The request with this id of the client's choice, if there is one.
    pub async fn mcp_approval_of_command(
        &self,
        user_id: i32,
        command_id: &str,
    ) -> Result<Option<McpApproval>, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query_opt(
                &format!(
                    "SELECT {COLUMNS} FROM {TABLES}
                     WHERE approval.user_id = $1 AND approval.command_id = $2"
                ),
                &[&user_id, &command_id],
            )
            .await?
            .as_ref()
            .map(read))
    }

    /// Stores a request. One with the same command id is returned instead.
    pub async fn ask_for_mcp_approval(
        &self,
        input: &McpApprovalInput,
    ) -> Result<McpApproval, StaffError> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        transaction
            .execute(
                "SELECT pg_advisory_xact_lock($1, $2)",
                &[&ASKING_LOCK, &input.user_id],
            )
            .await?;
        let waiting: i64 = transaction
            .query_one(
                "SELECT COUNT(*) FROM mcp_approvals
                 WHERE user_id = $1 AND command_id <> $2
                   AND status = 'waiting' AND expires_at > now()",
                &[&input.user_id, &input.command_id],
            )
            .await?
            .get(0);
        if waiting >= WAITING_AT_ONCE {
            return Err(StaffError::Conflict("too_many_requests_waiting"));
        }
        transaction
            .execute(
                "INSERT INTO mcp_approvals (universe_id, user_id, token_id, client,
                    client_address, tool, permission, command_id, arguments)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                 ON CONFLICT (user_id, command_id) DO NOTHING",
                &[
                    &input.universe_id,
                    &input.user_id,
                    &input.token_id,
                    &input.client,
                    &input.address,
                    &input.tool,
                    &input.permission,
                    &input.command_id,
                    &input.arguments,
                ],
            )
            .await?;
        transaction.commit().await?;
        drop(client);
        self.mcp_approval_of_command(input.user_id, &input.command_id)
            .await?
            .ok_or(StaffError::NotFound)
    }

    /// Requests about the universes of `scope`, newest first.
    pub async fn mcp_approvals(
        &self,
        scope: &StaffScope,
        filter: &McpApprovalFilter,
    ) -> Result<Vec<McpApproval>, StaffError> {
        const STATUSES: [&str; 6] = ["waiting", "done", "failed", "refused", "stopped", "expired"];
        if !(1..=200).contains(&filter.limit) {
            return Err(StaffError::Invalid("limit"));
        }
        if let Some(status) = &filter.status {
            if !STATUSES.contains(&status.as_str()) {
                return Err(StaffError::Invalid("status"));
            }
        }
        let universes = match scope {
            StaffScope::Everywhere => None,
            StaffScope::Universes(ids) => Some(ids.clone()),
        };
        Ok(self
            .pool
            .get()
            .await?
            .query(
                &format!(
                    "SELECT {COLUMNS} FROM {TABLES}
                     WHERE ($1::BIGINT[] IS NULL OR approval.universe_id = ANY ($1))
                       AND ($2::TEXT IS NULL OR $2 = CASE
                            WHEN approval.status = 'waiting' AND approval.expires_at <= now()
                            THEN 'expired' ELSE approval.status END)
                       AND ($3::INTEGER IS NULL OR approval.user_id = $3)
                       AND ($4::BIGINT IS NULL OR approval.id < $4)
                     ORDER BY approval.id DESC LIMIT $5"
                ),
                &[
                    &universes,
                    &filter.status,
                    &filter.user_id,
                    &filter.before_id,
                    &filter.limit,
                ],
            )
            .await?
            .iter()
            .map(read)
            .collect())
    }

    /// One request about a universe of `scope`.
    pub async fn mcp_approval(
        &self,
        scope: &StaffScope,
        id: i64,
    ) -> Result<McpApproval, StaffError> {
        self.pool
            .get()
            .await?
            .query_opt(
                &format!("SELECT {COLUMNS} FROM {TABLES} WHERE approval.id = $1"),
                &[&id],
            )
            .await?
            .as_ref()
            .map(read)
            .filter(|approval| match (scope, approval.universe_id) {
                (StaffScope::Everywhere, _) => true,
                (StaffScope::Universes(ids), Some(universe)) => ids.contains(&universe),
                (StaffScope::Universes(_), None) => false,
            })
            .ok_or(StaffError::NotFound)
    }

    /// Says no to a request.
    pub async fn refuse_mcp_approval(
        &self,
        actor: &StaffActor,
        approval: &McpApproval,
        reason: &str,
    ) -> Result<(), StaffError> {
        let reason = reason.trim();
        let id = approval.id;
        let mut client = self.pool.get().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            StaffActionSpec {
                name: "mcp.approval_refused",
                permission: Permission::McpApprove,
                destructive: false,
                target: match approval.universe_id {
                    Some(universe) => StaffTarget::in_universe(universe, "mcp_approval", id, None),
                    None => StaffTarget::platform("mcp_approval", id),
                },
                reason: (!reason.is_empty()).then(|| reason.to_string()),
            },
        )
        .await?;
        if reason.is_empty() {
            return Err(action.refuse(StaffError::Invalid("reason_required")).await);
        }
        if actor.user_id() == Some(approval.user_id) {
            return Err(action.refuse(StaffError::Conflict("own_request")).await);
        }
        let refused = action
            .transaction()
            .execute(
                "UPDATE mcp_approvals SET status = 'refused', decided_by = $2,
                        decided_at = clock_timestamp(), decision_reason = $3
                 WHERE id = $1 AND status = 'waiting' AND expires_at > clock_timestamp()",
                &[&id, &actor.user_id(), &reason],
            )
            .await?;
        if refused != 1 {
            return Err(action.refuse(StaffError::Conflict("approval_done")).await);
        }
        let about = json!({"tool": approval.tool, "requestedBy": approval.user_id});
        action.finish(None, Some(about)).await
    }

    /// A request that somebody approved but that could not be done. Does
    /// nothing if it was done or refused meanwhile.
    pub async fn end_mcp_approval(
        &self,
        id: i64,
        end: McpApprovalEnd,
        approver: Option<i32>,
        outcome: &str,
    ) -> Result<(), StaffError> {
        let status = match end {
            McpApprovalEnd::Failed => "failed",
            McpApprovalEnd::Stopped => "stopped",
        };
        self.pool
            .get()
            .await?
            .execute(
                "UPDATE mcp_approvals SET status = $2, decided_by = $3,
                        decided_at = clock_timestamp(), outcome = left($4, 100)
                 WHERE id = $1 AND status = 'waiting'",
                &[&id, &status, &approver, &outcome],
            )
            .await?;
        Ok(())
    }
}
