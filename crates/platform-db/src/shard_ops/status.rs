//! What staff see of the shards (SHD-015).

use std::time::Instant;

use serde_json::{json, Value};

use super::MoveError;
use crate::{Shard, ShardRouter};

#[derive(Debug, Clone, PartialEq)]
pub struct ShardOverview {
    pub shard_id: String,
    pub ordinal: i32,
    pub first: bool,
    pub draining: bool,
    pub answering: bool,
    pub latency_ms: Option<i32>,
    /// The numbers of the last measurement that worked; empty before the first.
    pub report: Value,
    pub measured_at_unix: Option<i64>,
}

/// A step of the migrations that this program comes with.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MigrationStep {
    pub version: i64,
    pub filename: String,
}

async fn measure(shard: &Shard, steps: &[MigrationStep]) -> Result<Value, MoveError> {
    let client = shard.database().pool.get().await?;
    let mut report: Value = client
        .query_one(
            "SELECT jsonb_build_object(
                'universes', COALESCE((SELECT jsonb_agg(jsonb_build_object(
                        'id', universe.id, 'name', universe.name, 'state', universe.state,
                        'players', (SELECT COUNT(*) FROM users
                                    WHERE users.universe_id = universe.id))
                        ORDER BY universe.id)
                    FROM universes AS universe
                    WHERE universe.id > 0 AND universe.state <> 'closed'), '[]'),
                'players', (SELECT COUNT(*) FROM users WHERE universe_id > 0),
                'connections', (SELECT COUNT(*) FROM pg_stat_activity
                                WHERE datname = current_database()),
                'databaseBytes', pg_database_size(current_database()),
                'lateJobs', (SELECT COUNT(*) FROM scheduled_tasks
                             WHERE status IN ('queued', 'running')
                               AND run_at < now() - INTERVAL '10 seconds'
                               AND (lease_until IS NULL OR lease_until < now())),
                'oldestLateSeconds', (SELECT COALESCE(EXTRACT(EPOCH FROM now() - MIN(run_at)), 0)::BIGINT
                             FROM scheduled_tasks
                             WHERE status IN ('queued', 'running')
                               AND run_at < now() - INTERVAL '10 seconds'
                               AND (lease_until IS NULL OR lease_until < now())),
                'workers', COALESCE((SELECT jsonb_agg(jsonb_build_object(
                        'service', service, 'instance', instance,
                        'silentSeconds', EXTRACT(EPOCH FROM now() - seen_at)::BIGINT)
                        ORDER BY service, instance)
                    FROM worker_heartbeats WHERE seen_at > now() - INTERVAL '10 minutes'), '[]'))",
            &[],
        )
        .await?
        .get(0);
    let applied = client
        .query(
            "SELECT version, filename, EXTRACT(EPOCH FROM applied_at)::BIGINT AS applied_at
             FROM universus_schema_migrations ORDER BY version",
            &[],
        )
        .await?;
    let pending: Vec<Value> = steps
        .iter()
        .filter(|step| {
            !applied
                .iter()
                .any(|row| row.get::<_, i64>("version") == step.version)
        })
        .map(|step| json!({"version": step.version, "name": step.filename}))
        .collect();
    report["applied"] = applied
        .iter()
        .map(|row| {
            json!({
                "version": row.get::<_, i64>("version"),
                "name": row.get::<_, String>("filename"),
                "appliedAt": row.get::<_, i64>("applied_at"),
            })
        })
        .collect();
    report["pending"] = pending.into();
    Ok(report)
}

impl ShardRouter {
    /// Asks a shard how it is, and keeps the answer in the directory. Returns
    /// whether it answered.
    pub async fn measure_shard(
        &self,
        shard: &Shard,
        steps: &[MigrationStep],
    ) -> Result<bool, MoveError> {
        let start = Instant::now();
        let mut latency = None;
        let report = async {
            shard
                .database()
                .pool
                .get()
                .await?
                .query_one("SELECT 1", &[])
                .await?;
            latency = i32::try_from(start.elapsed().as_millis()).ok();
            measure(shard, steps).await
        }
        .await;
        if let Err(error) = &report {
            tracing::warn!(shard_id = shard.shard_id(), %error, "the shard gave no report");
        }
        let report = report.ok();
        self.directory()
            .pool
            .get()
            .await?
            .execute(
                "INSERT INTO shard_status AS status
                    (shard_id, answering, latency_ms, report, measured_at, checked_at)
                 SELECT $1, $2::JSONB IS NOT NULL, $3, COALESCE($2, '{}'),
                        CASE WHEN $2 IS NOT NULL THEN now() END, now()
                 WHERE EXISTS (SELECT 1 FROM directory_shards WHERE shard_id = $1)
                 ON CONFLICT (shard_id) DO UPDATE
                 SET answering = EXCLUDED.answering, latency_ms = EXCLUDED.latency_ms,
                     checked_at = now(),
                     report = CASE WHEN EXCLUDED.answering THEN EXCLUDED.report
                                   ELSE status.report END,
                     measured_at = COALESCE(EXCLUDED.measured_at, status.measured_at)",
                &[&shard.shard_id(), &report, &latency],
            )
            .await?;
        Ok(report.is_some())
    }

    pub async fn shard_overview(&self) -> Result<Vec<ShardOverview>, MoveError> {
        let first = self.first_shard().shard_id();
        Ok(self
            .directory()
            .pool
            .get()
            .await?
            .query(
                // Nobody has looked for a minute: the shard may be anything by now.
                "SELECT shard.shard_id, shard.ordinal, shard.state,
                        COALESCE(status.answering
                                 AND status.checked_at > now() - INTERVAL '1 minute', FALSE)
                            AS answering,
                        status.latency_ms, COALESCE(status.report, '{}') AS report,
                        EXTRACT(EPOCH FROM status.measured_at)::BIGINT AS measured_at
                 FROM directory_shards AS shard
                 LEFT JOIN shard_status AS status ON status.shard_id = shard.shard_id
                 ORDER BY shard.ordinal",
                &[],
            )
            .await?
            .iter()
            .map(|row| {
                let shard_id: String = row.get("shard_id");
                let answering: bool = row.get("answering");
                ShardOverview {
                    first: shard_id == first,
                    shard_id,
                    ordinal: row.get("ordinal"),
                    draining: row.get::<_, String>("state") == "draining",
                    answering,
                    latency_ms: row
                        .get::<_, Option<i32>>("latency_ms")
                        .filter(|_| answering),
                    report: row.get("report"),
                    measured_at_unix: row.get("measured_at"),
                }
            })
            .collect())
    }

    /// Whether new universes may be made on this shard.
    pub async fn shard_is_draining(&self, shard_id: &str) -> Result<bool, MoveError> {
        Ok(self
            .directory()
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT 1 FROM directory_shards WHERE shard_id = $1 AND state = 'draining'",
                &[&shard_id],
            )
            .await?
            .is_some())
    }
}
