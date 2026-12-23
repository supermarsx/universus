//! What players had an assistant do: each command once, and all of them on
//! record for the player and for anti-cheat (MCP-022).
//!
//! The row is written before the route runs. It names the player, the tool, the
//! arguments and the time; fleets, messages and listings of the player hold the
//! same id with `mcp-` before it.

use serde_json::Value;

use crate::{older_than, Database, StaffError};

/// A command that still runs after this long was cut off.
const CUT_OFF_SECONDS: i32 = 60;

#[derive(Debug, Clone)]
pub struct McpCommandStart {
    pub user_id: i32,
    /// As the client chose it.
    pub command_id: String,
    pub universe_id: i64,
    pub call_id: i64,
    pub client: Option<String>,
    pub tool: String,
    pub fingerprint: [u8; 32],
    /// Without free text.
    pub arguments: Value,
    /// Whether the route recognizes the command itself, so that one that was
    /// cut off can simply run again.
    pub repeatable: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum McpCommandClaim {
    /// Run it now, and say afterwards how it went.
    New,
    /// It ran before, with this answer.
    Done {
        http_status: u16,
        answer: Value,
    },
    /// The id belongs to another command.
    OtherContent,
    Running,
    /// It was cut off, and may have happened or not.
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct McpActionRow {
    pub id: i64,
    pub created_at_unix: i64,
    pub client: Option<String>,
    pub tool: String,
    pub arguments: Value,
    pub state: String,
}

impl Database {
    /// What a repeated command would get. `None` if it is new.
    pub async fn mcp_command(
        &self,
        user_id: i32,
        command_id: &str,
        fingerprint: &[u8; 32],
        repeatable: bool,
    ) -> Result<Option<McpCommandClaim>, StaffError> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT fingerprint, state, http_status, answer,
                        created_at < now() - make_interval(secs => $3) AS cut_off
                 FROM mcp_commands WHERE user_id = $1 AND command_id = $2",
                &[&user_id, &command_id, &f64::from(CUT_OFF_SECONDS)],
            )
            .await?;
        Ok(row.and_then(|row| {
            if row.get::<_, &[u8]>("fingerprint") != fingerprint {
                return Some(McpCommandClaim::OtherContent);
            }
            match row.get("state") {
                "done" => Some(McpCommandClaim::Done {
                    http_status: u16::try_from(row.get::<_, i32>("http_status")).unwrap_or(500),
                    answer: row.get::<_, Option<Value>>("answer").unwrap_or_default(),
                }),
                "running" if !row.get::<_, bool>("cut_off") => Some(McpCommandClaim::Running),
                _ if repeatable => None,
                _ => Some(McpCommandClaim::Unknown),
            }
        }))
    }

    /// Takes a command for this call. Of two at once only one gets it.
    pub async fn claim_mcp_command(
        &self,
        command: &McpCommandStart,
    ) -> Result<McpCommandClaim, StaffError> {
        let fingerprint: &[u8] = &command.fingerprint;
        let claimed = self
            .pool
            .get()
            .await?
            .execute(
                "INSERT INTO mcp_commands AS known (user_id, command_id, universe_id, call_id,
                    client, tool, fingerprint, arguments)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                 ON CONFLICT (user_id, command_id) DO UPDATE
                 SET created_at = now(), call_id = EXCLUDED.call_id, state = 'running'
                 WHERE $9 AND known.fingerprint = EXCLUDED.fingerprint
                   AND (known.state = 'unknown' OR (known.state = 'running'
                        AND known.created_at < now() - make_interval(secs => $10)))",
                &[
                    &command.user_id,
                    &command.command_id,
                    &command.universe_id,
                    &command.call_id,
                    &command.client,
                    &command.tool,
                    &fingerprint,
                    &command.arguments,
                    &command.repeatable,
                    &f64::from(CUT_OFF_SECONDS),
                ],
            )
            .await?;
        if claimed == 1 {
            return Ok(McpCommandClaim::New);
        }
        Ok(self
            .mcp_command(
                command.user_id,
                &command.command_id,
                &command.fingerprint,
                false,
            )
            .await?
            // It was given back in this moment: the client tries once more.
            .unwrap_or(McpCommandClaim::Running))
    }

    pub async fn finish_mcp_command(
        &self,
        user_id: i32,
        command_id: &str,
        http_status: u16,
        answer: &Value,
    ) -> Result<(), StaffError> {
        self.pool
            .get()
            .await?
            .execute(
                "UPDATE mcp_commands SET state = 'done', http_status = $3, answer = $4
                 WHERE user_id = $1 AND command_id = $2 AND state = 'running'",
                &[&user_id, &command_id, &i32::from(http_status), &answer],
            )
            .await?;
        Ok(())
    }

    /// Nothing was done, so the id is free again.
    pub async fn drop_mcp_command(&self, user_id: i32, command_id: &str) -> Result<(), StaffError> {
        self.pool
            .get()
            .await?
            .execute(
                "DELETE FROM mcp_commands
                 WHERE user_id = $1 AND command_id = $2 AND state = 'running'",
                &[&user_id, &command_id],
            )
            .await?;
        Ok(())
    }

    /// The game did not say whether it was done.
    pub async fn lose_mcp_command(&self, user_id: i32, command_id: &str) -> Result<(), StaffError> {
        self.pool
            .get()
            .await?
            .execute(
                "UPDATE mcp_commands SET state = 'unknown'
                 WHERE user_id = $1 AND command_id = $2 AND state = 'running'",
                &[&user_id, &command_id],
            )
            .await?;
        Ok(())
    }

    /// What assistants did for a player, newest first.
    pub async fn mcp_actions_of(
        &self,
        user_id: i32,
        before_id: Option<i64>,
        limit: i64,
    ) -> Result<Vec<McpActionRow>, StaffError> {
        if !(1..=100).contains(&limit) {
            return Err(StaffError::Invalid("limit"));
        }
        Ok(self
            .pool
            .get()
            .await?
            .query(
                &format!(
                    "SELECT id, EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at, client, tool,
                            arguments, state
                     FROM mcp_commands
                     WHERE user_id = $1 AND {}
                     ORDER BY mcp_commands.created_at DESC, id DESC LIMIT $3",
                    older_than("mcp_commands", "", "created_at", "$2::BIGINT")
                ),
                &[&user_id, &before_id, &limit],
            )
            .await?
            .iter()
            .map(|row| McpActionRow {
                id: row.get("id"),
                created_at_unix: row.get("created_at"),
                client: row.get("client"),
                tool: row.get("tool"),
                arguments: row.get("arguments"),
                state: row.get("state"),
            })
            .collect())
    }
}
