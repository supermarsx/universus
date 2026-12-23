//! What staff order about shards. It is only written down here, in the
//! directory; the sharding service does it.

use platform_auth::Permission;
use serde_json::json;

use super::{Done, Work};
use crate::{StaffError, StaffTarget};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShardChange {
    /// A draining shard takes no new universe.
    Drain {
        shard_id: String,
        draining: bool,
    },
    MoveUniverse {
        universe_id: i64,
        target_shard_id: String,
        /// What was in the way when it was planned.
        blocked: bool,
    },
    CancelMove {
        move_id: i64,
    },
    RunMigrations {
        shard_id: String,
    },
}

impl ShardChange {
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Drain { draining: true, .. } => "shard.drain",
            Self::Drain { .. } => "shard.reopen",
            Self::MoveUniverse { .. } => "shard.move_universe",
            Self::CancelMove { .. } => "shard.cancel_move",
            Self::RunMigrations { .. } => "shard.migrate",
        }
    }

    pub const fn permission(&self) -> Permission {
        Permission::ServerMigrations
    }

    pub(super) fn target(&self) -> StaffTarget {
        match self {
            Self::Drain { shard_id, .. } | Self::RunMigrations { shard_id } => {
                StaffTarget::platform("shard", shard_id)
            }
            Self::MoveUniverse { universe_id, .. } => {
                StaffTarget::platform("universe", universe_id)
            }
            Self::CancelMove { move_id } => StaffTarget::platform("shard_move", move_id),
        }
    }

    pub(super) async fn apply(&self, work: &Work<'_>) -> Result<Done, StaffError> {
        let transaction = work.transaction;
        // These orders depend on each other.
        transaction
            .execute(
                "SELECT pg_advisory_xact_lock(hashtext('universus-shard-orders'))",
                &[],
            )
            .await?;
        match self {
            Self::Drain { shard_id, draining } => {
                let state = if *draining { "draining" } else { "active" };
                let before: String = transaction
                    .query_opt(
                        "SELECT state FROM directory_shards WHERE shard_id = $1 FOR UPDATE",
                        &[shard_id],
                    )
                    .await?
                    .ok_or(StaffError::NotFound)?
                    .get(0);
                transaction
                    .execute(
                        "UPDATE directory_shards SET state = $2 WHERE shard_id = $1",
                        &[shard_id, &state],
                    )
                    .await?;
                Ok(Done::new(
                    json!({"state": before}),
                    json!({"shardId": shard_id, "state": state}),
                ))
            }
            Self::MoveUniverse {
                universe_id,
                target_shard_id,
                blocked,
            } => {
                if transaction
                    .query_opt("SELECT 1 FROM shard_moves WHERE finished_at IS NULL", &[])
                    .await?
                    .is_some()
                {
                    return Err(StaffError::Conflict("move_open"));
                }
                if *blocked {
                    return Err(StaffError::Conflict("move_blocked"));
                }
                let row = transaction
                    .query_opt(
                        "INSERT INTO shard_moves
                            (universe_id, source_shard_id, target_shard_id, requested_by)
                         SELECT universe_id, shard_id, $2, $3 FROM directory_universes
                         WHERE universe_id = $1 AND shard_id <> $2
                         RETURNING id, source_shard_id",
                        &[universe_id, target_shard_id, &work.staff_id],
                    )
                    .await?
                    .ok_or(StaffError::Conflict("move_blocked"))?;
                Ok(Done {
                    before: json!({"shardId": row.get::<_, String>("source_shard_id")}),
                    after: json!({"shardId": target_shard_id, "moveId": row.get::<_, i64>("id")}),
                    answer: json!({"moveId": row.get::<_, i64>("id")}),
                })
            }
            Self::CancelMove { move_id } => {
                let phase: String = transaction
                    .query_opt(
                        "SELECT phase FROM shard_moves WHERE id = $1 FOR UPDATE",
                        &[move_id],
                    )
                    .await?
                    .ok_or(StaffError::NotFound)?
                    .get(0);
                if !matches!(phase.as_str(), "copying" | "freezing" | "verifying") {
                    return Err(StaffError::Conflict("move_past_return"));
                }
                transaction
                    .execute(
                        "UPDATE shard_moves SET cancel_requested = TRUE WHERE id = $1",
                        &[move_id],
                    )
                    .await?;
                Ok(Done::new(
                    json!({"phase": phase}),
                    json!({"moveId": move_id, "cancelRequested": true}),
                ))
            }
            Self::RunMigrations { shard_id } => {
                let pending: bool = transaction
                    .query_opt(
                        "SELECT COALESCE(jsonb_array_length(report->'pending'), 0) > 0
                         FROM shard_status WHERE shard_id = $1",
                        &[shard_id],
                    )
                    .await?
                    .is_some_and(|row| row.get(0));
                if transaction
                    .query_opt(
                        "SELECT 1 FROM shard_migration_runs
                         WHERE shard_id = $1 AND finished_at IS NULL",
                        &[shard_id],
                    )
                    .await?
                    .is_some()
                {
                    return Err(StaffError::Conflict("run_open"));
                }
                if !pending {
                    return Err(StaffError::Conflict("nothing_pending"));
                }
                let run_id: i64 = transaction
                    .query_one(
                        "INSERT INTO shard_migration_runs (shard_id, requested_by)
                         VALUES ($1, $2) RETURNING id",
                        &[shard_id, &work.staff_id],
                    )
                    .await?
                    .get(0);
                Ok(Done::new(json!({}), json!({"runId": run_id})))
            }
        }
    }
}
