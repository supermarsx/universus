//! Versions of the MCP policy, and the numbers behind the request limits.
//!
//! The document is opaque here: `platform-policy` reads and checks it.

use std::collections::HashMap;

use platform_auth::Permission;
use serde_json::{json, Value};

use crate::{Database, StaffAction, StaffActionSpec, StaffActor, StaffError, StaffTarget};

#[derive(Debug, Clone, PartialEq)]
pub struct McpPolicyVersion {
    pub version: i64,
    pub document: Value,
    pub reason: String,
    pub created_by: Option<i32>,
    pub created_by_name: Option<String>,
    pub created_at_unix: i64,
    pub restored_from: Option<i64>,
}

/// What a new version is made of.
#[derive(Debug, Clone)]
pub enum McpPolicyChange {
    /// `base` is the version the editor started from. If another one is in force
    /// by now, nothing is saved.
    Replace {
        base: i64,
        document: Value,
    },
    Restore {
        base: i64,
        version: i64,
    },
    /// Turns a server, or `oauth`, on or off, whatever else has changed
    /// meanwhile.
    Switch {
        server: &'static str,
        on: bool,
    },
}

/// Commands whose repetition is answered without a second effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RepeatableCommand {
    FleetLaunch,
    Message,
    ChatLine,
}

const VERSION: &str = "SELECT version.version, version.document, version.reason,
        version.created_by, users.username::TEXT AS created_by_name,
        EXTRACT(EPOCH FROM version.created_at)::BIGINT AS created_at, version.restored_from
    FROM mcp_policy_versions AS version LEFT JOIN users ON users.id = version.created_by";

fn policy_version(row: &tokio_postgres::Row) -> McpPolicyVersion {
    McpPolicyVersion {
        version: row.get("version"),
        document: row.get("document"),
        reason: row.get("reason"),
        created_by: row.get("created_by"),
        created_by_name: row.get("created_by_name"),
        created_at_unix: row.get("created_at"),
        restored_from: row.get("restored_from"),
    }
}

impl Database {
    /// The version in force. `None` if there is none, which denies everything.
    pub async fn mcp_policy(&self) -> Result<Option<McpPolicyVersion>, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query_opt(
                &format!("{VERSION} ORDER BY version.version DESC LIMIT 1"),
                &[],
            )
            .await?
            .as_ref()
            .map(policy_version))
    }

    pub async fn mcp_policy_at(&self, version: i64) -> Result<McpPolicyVersion, StaffError> {
        self.pool
            .get()
            .await?
            .query_opt(
                &format!("{VERSION} WHERE version.version = $1"),
                &[&version],
            )
            .await?
            .as_ref()
            .map(policy_version)
            .ok_or(StaffError::NotFound)
    }

    /// Newest first.
    pub async fn mcp_policy_versions(
        &self,
        before: Option<i64>,
        limit: i64,
    ) -> Result<Vec<McpPolicyVersion>, StaffError> {
        if !(1..=100).contains(&limit) {
            return Err(StaffError::Invalid("limit"));
        }
        Ok(self
            .pool
            .get()
            .await?
            .query(
                &format!(
                    "{VERSION} WHERE $1::BIGINT IS NULL OR version.version < $1
                     ORDER BY version.version DESC LIMIT $2"
                ),
                &[&before, &limit],
            )
            .await?
            .iter()
            .map(policy_version)
            .collect())
    }

    /// Adds a version, which is in force from the next call on. The caller has
    /// checked the document of [`McpPolicyChange::Replace`].
    pub async fn change_mcp_policy(
        &self,
        actor: &StaffActor,
        change: &McpPolicyChange,
        reason: &str,
    ) -> Result<McpPolicyVersion, StaffError> {
        let mut client = self.pool.get().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            StaffActionSpec {
                name: match change {
                    McpPolicyChange::Replace { .. } => "mcp.policy_changed",
                    McpPolicyChange::Restore { .. } => "mcp.policy_restored",
                    McpPolicyChange::Switch { .. } => "mcp.server_switched",
                },
                permission: Permission::SecurityManage,
                destructive: true,
                target: StaffTarget::platform("mcp_policy", "current"),
                reason: Some(reason.to_string()),
            },
        )
        .await?;
        // Readers go on; writers come one after the other.
        action
            .transaction()
            .batch_execute("LOCK TABLE mcp_policy_versions IN SHARE ROW EXCLUSIVE MODE")
            .await?;
        let current = action
            .transaction()
            .query_opt(
                &format!("{VERSION} ORDER BY version.version DESC LIMIT 1"),
                &[],
            )
            .await?
            .as_ref()
            .map(policy_version);
        let in_force = current.as_ref().map_or(0, |current| current.version);
        let outdated = match change {
            McpPolicyChange::Replace { base, .. } | McpPolicyChange::Restore { base, .. } => {
                *base != in_force
            }
            McpPolicyChange::Switch { .. } => false,
        };
        if outdated {
            return Err(action.refuse(StaffError::Conflict("policy_changed")).await);
        }
        let (document, restored_from) = match change {
            McpPolicyChange::Replace { document, .. } => (document.clone(), None),
            McpPolicyChange::Restore { version, .. } => {
                let old = action
                    .transaction()
                    .query_opt(
                        "SELECT document FROM mcp_policy_versions WHERE version = $1",
                        &[version],
                    )
                    .await?;
                match old {
                    Some(row) => (row.get("document"), Some(*version)),
                    None => return Err(action.refuse(StaffError::NotFound).await),
                }
            }
            McpPolicyChange::Switch { server, on } => {
                let mut document = current
                    .as_ref()
                    .map(|current| current.document.clone())
                    .unwrap_or_default();
                match document["servers"].as_object_mut() {
                    // `oauth` is missing in documents older than it.
                    Some(switches) => {
                        switches.insert(server.to_string(), json!(on));
                    }
                    None => {
                        return Err(action
                            .refuse(StaffError::Conflict("policy_unreadable"))
                            .await)
                    }
                }
                (document, None)
            }
        };
        if current
            .as_ref()
            .is_some_and(|current| current.document == document)
        {
            return Err(action.refuse(StaffError::Conflict("no_change")).await);
        }
        let row = action
            .transaction()
            .query_one(
                "INSERT INTO mcp_policy_versions (document, reason, created_by, restored_from)
                 VALUES ($1, $2, $3, $4) RETURNING version",
                &[&document, &reason.trim(), &actor.user_id(), &restored_from],
            )
            .await?;
        let row = action
            .transaction()
            .query_one(
                &format!("{VERSION} WHERE version.version = $1"),
                &[&row.get::<_, i64>("version")],
            )
            .await?;
        let saved = policy_version(&row);
        // The documents stay in their own table for good.
        action
            .finish(
                Some(json!({ "version": in_force })),
                Some(json!({ "version": saved.version, "restoredFrom": restored_from })),
            )
            .await?;
        Ok(saved)
    }

    /// Ends every MCP token of an account, of both servers. Returns how many.
    pub async fn revoke_mcp_tokens_of(
        &self,
        actor: &StaffActor,
        user_id: i32,
        reason: &str,
    ) -> Result<i64, StaffError> {
        let universe_id = self.player_universe(user_id).await?;
        let mut client = self.pool.get().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            StaffActionSpec {
                name: "mcp.credentials_revoked",
                permission: Permission::SecurityManage,
                destructive: true,
                target: StaffTarget::player(universe_id, user_id),
                reason: Some(reason.to_string()),
            },
        )
        .await?;
        let revoked = action
            .transaction()
            .execute(
                "UPDATE mcp_tokens SET revoked_at = now()
                 WHERE user_id = $1 AND universe_id = $2 AND revoked_at IS NULL",
                &[&user_id, &universe_id],
            )
            .await?;
        let revoked = i64::try_from(revoked).unwrap_or(i64::MAX);
        action
            .finish(None, Some(json!({ "revoked": revoked })))
            .await?;
        Ok(revoked)
    }

    /// Whole numbers among the settings, by key. What is missing or malformed is
    /// left out.
    pub async fn whole_settings(&self, keys: &[&str]) -> Result<HashMap<String, u32>, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query(
                "SELECT parameter_key::TEXT AS key, current_value::BIGINT AS value
                 FROM config_parameters
                 WHERE parameter_key = ANY ($1) AND current_value ~ '^[0-9]{1,9}$'",
                &[&keys],
            )
            .await?
            .iter()
            .filter_map(|row| {
                Some((
                    row.get("key"),
                    u32::try_from(row.get::<_, i64>("value")).ok()?,
                ))
            })
            .collect())
    }

    /// Whether a command was carried out before, so that repeating it only
    /// repeats the answer.
    pub async fn command_was_accepted(
        &self,
        command: RepeatableCommand,
        universe_id: i64,
        user_id: i32,
        command_id: &str,
    ) -> Result<bool, StaffError> {
        let exists = match command {
            RepeatableCommand::FleetLaunch => {
                "SELECT 1 FROM fleets WHERE universe_id = $1 AND user_id = $2 AND command_id = $3"
            }
            RepeatableCommand::Message => {
                "SELECT 1 FROM messages JOIN users ON users.id = messages.from_user_id
                 WHERE users.universe_id = $1 AND from_user_id = $2 AND command_id = $3"
            }
            RepeatableCommand::ChatLine => {
                "SELECT 1 FROM chat_messages AS line JOIN users ON users.id = line.user_id
                 WHERE users.universe_id = $1 AND line.user_id = $2 AND line.command_id = $3"
            }
        };
        Ok(self
            .pool
            .get()
            .await?
            .query_opt(
                &format!("{exists} LIMIT 1"),
                &[&universe_id, &user_id, &command_id],
            )
            .await?
            .is_some())
    }
}
