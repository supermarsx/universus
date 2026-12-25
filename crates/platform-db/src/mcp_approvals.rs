//! Requests of staff assistants that wait for a second person (MCP-011).
//!
//! Asking stores the request and does nothing else. The admin API sends an
//! approved one through the route of the tool with [`StaffActor::approved`];
//! [`crate::StaffAction`] then checks both people, and marks the request as
//! done in the transaction of the change itself.
//!
//! A change on another shard cannot be in that transaction. Then the request is
//! `running` until the receipt that the change left there says how it ended; see
//! step 284.

use crate::rbac::LOCK_CHANGE;
use platform_auth::Permission;
use serde_json::{json, Value};

use crate::{
    older_than, Database, StaffAction, StaffActionSpec, StaffActor, StaffError, StaffScope,
    StaffTarget,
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
    approval.decision_reason, approval.outcome, approval.answer,
    approval.change_id::TEXT AS change_id, approval.target_shard_id,
    approval.approver_universe_id, approval.approver_proof_at::TEXT AS approver_proof_at,
    EXTRACT(EPOCH FROM approval.finished_at)::BIGINT AS finished_at,
    COALESCE(approval.decided_at < clock_timestamp() - INTERVAL '15 minutes', FALSE) AS late";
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
    /// `waiting`, `running`, `done`, `failed`, `refused`, `stopped` or `expired`.
    pub status: String,
    pub created_at_unix: i64,
    pub expires_at_unix: i64,
    pub decided_by: Option<i32>,
    pub decided_by_name: Option<String>,
    pub decided_at_unix: Option<i64>,
    pub decision_reason: Option<String>,
    pub outcome: Option<String>,
    pub answer: Option<Value>,
    /// Only of a change on another shard, from its approval on.
    pub elsewhere: Option<McpApprovalElsewhere>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct McpApprovalElsewhere {
    pub change_id: String,
    pub target_shard_id: String,
    pub approver_universe_id: i64,
    pub approver_proof_at: String,
    /// The approval is so old that the change must not begin any more.
    pub late: bool,
    pub finished_at_unix: Option<i64>,
}

/// How a change on another shard ended, according to its receipt.
#[derive(Debug, Clone, PartialEq)]
pub struct McpChangeEnd {
    pub done: bool,
    /// Why it was not done.
    pub outcome: Option<String>,
    pub answer: Option<Value>,
}

fn read_elsewhere(row: &tokio_postgres::Row) -> Option<McpApprovalElsewhere> {
    Some(McpApprovalElsewhere {
        change_id: row.get::<_, Option<String>>("change_id")?,
        target_shard_id: row.get::<_, Option<String>>("target_shard_id")?,
        approver_universe_id: row.get::<_, Option<i64>>("approver_universe_id")?,
        approver_proof_at: row.get::<_, Option<String>>("approver_proof_at")?,
        late: row.get("late"),
        finished_at_unix: row.get("finished_at"),
    })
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
        elsewhere: read_elsewhere(row),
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
    /// Display eligibility only. The deciding transaction rechecks the roster.
    pub async fn sole_staff_admin(&self, user_id: i32) -> Result<bool, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query_one("SELECT sole_staff_admin($1)", &[&user_id])
            .await?
            .get(0))
    }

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
        const STATUSES: [&str; 7] = [
            "waiting", "running", "done", "failed", "refused", "stopped", "expired",
        ];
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
                       AND {}
                     ORDER BY approval.created_at DESC, approval.id DESC LIMIT $5",
                    older_than("mcp_approvals", "approval.", "created_at", "$4::BIGINT")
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
        let target = self.mcp_approval_target(approval).await?;
        let mut client = self.pool.get().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            StaffActionSpec {
                name: "mcp.approval_refused",
                permission: Permission::McpApprove,
                destructive: false,
                target,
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

    /// Whoever decides needs the right for the universe of the change. If that is
    /// on another shard, the decision is on record in the one of the asker.
    async fn mcp_approval_target(&self, approval: &McpApproval) -> Result<StaffTarget, StaffError> {
        let Some(universe_id) = approval.universe_id else {
            return Ok(StaffTarget::platform("mcp_approval", approval.id));
        };
        let recorded_in: Option<i64> = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT CASE WHEN NOT EXISTS (SELECT 1 FROM universes WHERE id = $1)
                        THEN (SELECT universe_id FROM users WHERE id = $2) END",
                &[&universe_id, &approval.user_id],
            )
            .await?
            .get(0);
        Ok(
            StaffTarget::in_universe(universe_id, "mcp_approval", approval.id, None)
                .recorded_in(recorded_in),
        )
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

    // ----- Changes on another shard. Where the request is: ----------------

    /// Puts the approval on record, before the change begins on the shard
    /// `target_shard_id`. From here on the request does not wait any more.
    pub async fn start_mcp_change(
        &self,
        actor: &StaffActor,
        approver_universe_id: i64,
        approval: &McpApproval,
        permission: Permission,
        target_shard_id: &str,
    ) -> Result<(), StaffError> {
        let id = approval.id;
        let reason = approval.arguments["reason"]
            .as_str()
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
            .unwrap_or(&approval.tool);
        let target = self.mcp_approval_target(approval).await?;
        let mut client = self.pool.get().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            StaffActionSpec {
                name: "mcp.approval_approved",
                permission: Permission::McpApprove,
                destructive: true,
                target,
                reason: Some(reason.chars().take(500).collect()),
            },
        )
        .await?;
        if !action.also_holds(permission).await? {
            return Err(action.refuse(StaffError::PermissionDenied).await);
        }
        let approver = actor.user_id();
        if approver == Some(approval.user_id) {
            return Err(action.refuse(StaffError::Conflict("own_request")).await);
        }
        action
            .transaction()
            .execute(
                "SELECT 1 FROM mcp_approvals WHERE id = $1 FOR UPDATE",
                &[&id],
            )
            .await?;
        // A statement of its own, because the lock may have taken a while.
        let row = action
            .transaction()
            .query_opt(
                "SELECT status, expires_at <= clock_timestamp() AS expired
                 FROM mcp_approvals WHERE id = $1 AND user_id = $2",
                &[&id, &approval.user_id],
            )
            .await?;
        let refusal = match row {
            None => Some(StaffError::NotFound),
            Some(row) if row.get::<_, &str>("status") != "waiting" => {
                Some(StaffError::Conflict("approval_done"))
            }
            Some(row) if row.get("expired") => Some(StaffError::Conflict("approval_expired")),
            Some(_) => None,
        };
        if let Some(refusal) = refusal {
            return Err(action.refuse(refusal).await);
        }
        action
            .transaction()
            .execute(
                "UPDATE mcp_approvals
                 SET status = 'running', decided_by = $2, decided_at = clock_timestamp(),
                     change_id = gen_random_uuid(), target_shard_id = $3,
                     approver_universe_id = $4, approver_proof_at = $5::TEXT::TIMESTAMPTZ
                 WHERE id = $1",
                &[
                    &id,
                    &approver,
                    &target_shard_id,
                    &approver_universe_id,
                    &action.proof_at(),
                ],
            )
            .await?;
        let about = json!({
            "tool": approval.tool,
            "requestedBy": approval.user_id,
            "targetShardId": target_shard_id,
            "universeId": approval.universe_id,
        });
        action.finish(None, Some(about)).await
    }

    /// The player is on another shard now. Only after a receipt on the old one
    /// says that nothing was done there: the change gets a new number.
    pub async fn move_mcp_change(
        &self,
        id: i64,
        change_id: &str,
        target_shard_id: &str,
    ) -> Result<(), StaffError> {
        self.pool
            .get()
            .await?
            .execute(
                "UPDATE mcp_approvals SET change_id = gen_random_uuid(), target_shard_id = $3
                 WHERE id = $1 AND status = 'running' AND change_id = $2::TEXT::UUID",
                &[&id, &change_id, &target_shard_id],
            )
            .await?;
        Ok(())
    }

    /// Writes down what the receipt of the change says. Does nothing if somebody
    /// else already has.
    pub async fn finish_mcp_change(
        &self,
        id: i64,
        change_id: &str,
        end: &McpChangeEnd,
    ) -> Result<(), StaffError> {
        let status = match end.outcome.as_deref() {
            _ if end.done => "done",
            Some("requester_lost_access" | "approver_lost_access" | "not_done_in_time") => {
                "stopped"
            }
            _ => "failed",
        };
        self.pool
            .get()
            .await?
            .execute(
                "UPDATE mcp_approvals
                 SET status = $3, outcome = $4, answer = $5, finished_at = clock_timestamp()
                 WHERE id = $1 AND status = 'running' AND change_id = $2::TEXT::UUID",
                &[&id, &change_id, &status, &end.outcome, &end.answer],
            )
            .await?;
        Ok(())
    }

    /// Changes that were approved a while ago and have not ended: the service
    /// stopped, or a shard did not answer.
    pub async fn unfinished_mcp_changes(
        &self,
        older_than: std::time::Duration,
    ) -> Result<Vec<i64>, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query(
                "SELECT id FROM mcp_approvals
                 WHERE status = 'running'
                   AND decided_at <= clock_timestamp() - make_interval(secs => $1)
                 ORDER BY decided_at LIMIT 100",
                &[&older_than.as_secs_f64()],
            )
            .await?
            .iter()
            .map(|row| row.get(0))
            .collect())
    }

    // ----- Where the change is made: --------------------------------------

    /// How a change ended, or `None` if it has not, as far as anybody can see.
    pub async fn mcp_change_end(
        &self,
        change_id: &str,
    ) -> Result<Option<McpChangeEnd>, StaffError> {
        let client = self.pool.get().await?;
        change_end(&**client, change_id).await
    }

    /// Makes sure that the change does not happen any more, unless it has. The
    /// receipt that then exists says which.
    pub async fn give_up_mcp_change(
        &self,
        home_shard_id: &str,
        approval: &McpApproval,
        change_id: &str,
        outcome: &str,
    ) -> Result<McpChangeEnd, StaffError> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        transaction
            .batch_execute("SET LOCAL lock_timeout = '5s'")
            .await?;
        transaction.execute(LOCK_CHANGE, &[&change_id]).await?;
        transaction
            .execute(
                "INSERT INTO mcp_change_receipts (change_id, home_shard_id, approval_id,
                    requested_by, approved_by, tool, done, outcome)
                 VALUES ($1::TEXT::UUID, $2, $3, $4, $5, $6, FALSE, left($7, 100))
                 ON CONFLICT (change_id) DO NOTHING",
                &[
                    &change_id,
                    &home_shard_id,
                    &approval.id,
                    &approval.user_id,
                    &approval.decided_by,
                    &approval.tool,
                    &outcome,
                ],
            )
            .await?;
        let end = change_end(&*transaction, change_id)
            .await?
            .ok_or_else(|| StaffError::Database("a receipt was not kept".to_string()))?;
        transaction.commit().await?;
        Ok(end)
    }
}

async fn change_end(
    client: &impl tokio_postgres::GenericClient,
    change_id: &str,
) -> Result<Option<McpChangeEnd>, StaffError> {
    Ok(client
        .query_opt(
            "SELECT done, outcome, answer FROM mcp_change_receipts
             WHERE change_id = $1::TEXT::UUID",
            &[&change_id],
        )
        .await?
        .map(|row| McpChangeEnd {
            done: row.get("done"),
            outcome: row.get("outcome"),
            answer: row.get("answer"),
        }))
}
