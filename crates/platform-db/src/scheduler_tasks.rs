//! Scheduled task queue with owner leases.

use tokio_postgres::types::Json;

use crate::{Database, DbResult};

#[derive(Clone)]
pub struct ScheduledTaskRow {
    pub id: i64,
    pub task_type: String,
    pub payload: serde_json::Value,
    pub status: String,
    pub run_at_unix: i64,
    pub attempt_count: i32,
    pub lease_owner: Option<String>,
    pub lease_until_unix: Option<i64>,
}

#[derive(Clone)]
pub struct ScheduledTaskCreateInput {
    pub task_type: String,
    pub payload: serde_json::Value,
    pub run_at_unix: i64,
    pub task_key: Option<String>,
}

impl Database {
    async fn ensure_scheduler_schema(&self) -> DbResult<()> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .batch_execute(
                "CREATE TABLE IF NOT EXISTS scheduled_tasks (
                    id BIGSERIAL PRIMARY KEY,
                    task_type TEXT NOT NULL,
                    payload JSONB NOT NULL,
                    status TEXT NOT NULL DEFAULT 'queued',
                    run_at TIMESTAMPTZ NOT NULL,
                    task_key TEXT,
                    attempt_count INTEGER NOT NULL DEFAULT 0,
                    last_error TEXT,
                    lease_owner TEXT,
                    lease_until TIMESTAMPTZ,
                    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                    completed_at TIMESTAMPTZ
                );
                CREATE INDEX IF NOT EXISTS idx_scheduled_tasks_due
                    ON scheduled_tasks (status, run_at);
                CREATE INDEX IF NOT EXISTS idx_scheduled_tasks_lease
                    ON scheduled_tasks (lease_until);
                CREATE UNIQUE INDEX IF NOT EXISTS idx_scheduled_tasks_task_key
                    ON scheduled_tasks (task_key);",
            )
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn enqueue_scheduled_task(
        &self,
        input: ScheduledTaskCreateInput,
    ) -> DbResult<ScheduledTaskRow> {
        self.ensure_scheduler_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "INSERT INTO scheduled_tasks (task_type, payload, run_at, task_key)
                 VALUES ($1, $2, TIMESTAMPTZ 'epoch' + ($3::BIGINT * INTERVAL '1 second'), $4)
                 ON CONFLICT (task_key) DO UPDATE SET
                    run_at = LEAST(scheduled_tasks.run_at, EXCLUDED.run_at),
                    updated_at = now()
                 RETURNING
                    id,
                    task_type,
                    payload,
                    status,
                    EXTRACT(EPOCH FROM run_at)::BIGINT AS run_at_unix,
                    attempt_count,
                    lease_owner,
                    CASE
                        WHEN lease_until IS NULL THEN NULL
                        ELSE EXTRACT(EPOCH FROM lease_until)::BIGINT
                    END AS lease_until_unix",
                &[
                    &input.task_type,
                    &Json(input.payload),
                    &input.run_at_unix,
                    &input.task_key,
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(map_scheduled_task_row(&row))
    }

    pub async fn claim_due_scheduled_tasks(
        &self,
        worker_id: &str,
        limit: i64,
        lease_seconds: i64,
    ) -> DbResult<Vec<ScheduledTaskRow>> {
        self.ensure_scheduler_schema().await?;
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let safe_limit = limit.clamp(1, 500);
        let safe_lease = lease_seconds.max(5);
        let tx = client
            .transaction()
            .await
            .map_err(|error| error.to_string())?;
        let rows = tx
            .query(
                "WITH candidates AS (
                    SELECT id
                    FROM scheduled_tasks
                    WHERE status IN ('queued', 'retry', 'running')
                      AND run_at <= now()
                      AND (lease_until IS NULL OR lease_until < now())
                    ORDER BY run_at ASC, id ASC
                    FOR UPDATE SKIP LOCKED
                    LIMIT $1
                )
                UPDATE scheduled_tasks t
                SET
                    status = 'running',
                    lease_owner = $2,
                    lease_until = now() + ($3::BIGINT * INTERVAL '1 second'),
                    updated_at = now()
                FROM candidates
                WHERE t.id = candidates.id
                RETURNING
                    t.id,
                    t.task_type,
                    t.payload,
                    t.status,
                    EXTRACT(EPOCH FROM t.run_at)::BIGINT AS run_at_unix,
                    t.attempt_count,
                    t.lease_owner,
                    CASE
                        WHEN t.lease_until IS NULL THEN NULL
                        ELSE EXTRACT(EPOCH FROM t.lease_until)::BIGINT
                    END AS lease_until_unix",
                &[&safe_limit, &worker_id, &safe_lease],
            )
            .await
            .map_err(|error| error.to_string())?;
        tx.commit().await.map_err(|error| error.to_string())?;
        Ok(rows
            .into_iter()
            .map(|row| map_scheduled_task_row(&row))
            .collect())
    }

    /// Complete by id for legacy callers that do not participate in leases.
    /// Lease-based workers must use `complete_scheduled_task_for_owner`.
    pub async fn complete_scheduled_task(&self, task_id: i64) -> DbResult<bool> {
        self.ensure_scheduler_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "UPDATE scheduled_tasks
                 SET
                    status = 'completed',
                    lease_owner = NULL,
                    lease_until = NULL,
                    completed_at = now(),
                    updated_at = now()
                 WHERE id = $1",
                &[&task_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected > 0)
    }

    /// Complete a running task only while `lease_owner` still holds its live
    /// lease. A worker whose lease expired cannot overwrite a retry or a newer
    /// worker's result after the task is re-claimed.
    pub async fn complete_scheduled_task_for_owner(
        &self,
        task_id: i64,
        lease_owner: &str,
    ) -> DbResult<bool> {
        self.ensure_scheduler_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "UPDATE scheduled_tasks
                 SET
                    status = 'completed',
                    lease_owner = NULL,
                    lease_until = NULL,
                    completed_at = now(),
                    updated_at = now()
                 WHERE id = $1
                   AND status = 'running'
                   AND lease_owner = $2
                   AND lease_until >= now()",
                &[&task_id, &lease_owner],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected > 0)
    }

    /// Fail by id for legacy callers that do not participate in leases.
    /// Lease-based workers must use `fail_scheduled_task_for_owner`.
    pub async fn fail_scheduled_task(
        &self,
        task_id: i64,
        error_message: &str,
        retry_delay_secs: i64,
        max_attempts: i32,
    ) -> DbResult<bool> {
        self.ensure_scheduler_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let delay_secs = retry_delay_secs.max(1);
        let attempts = max_attempts.max(1);
        let affected = client
            .execute(
                "UPDATE scheduled_tasks
                 SET
                    attempt_count = attempt_count + 1,
                    status = CASE
                        WHEN attempt_count + 1 >= $4 THEN 'failed'
                        ELSE 'retry'
                    END,
                    run_at = CASE
                        WHEN attempt_count + 1 >= $4 THEN run_at
                        ELSE now() + ($3::BIGINT * INTERVAL '1 second')
                    END,
                    last_error = $2,
                    lease_owner = NULL,
                    lease_until = NULL,
                    updated_at = now()
                 WHERE id = $1",
                &[&task_id, &error_message, &delay_secs, &attempts],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected > 0)
    }

    /// Record failure only for the worker that still owns the live lease.
    /// This is the scheduler-safe counterpart to the legacy id-only method.
    pub async fn fail_scheduled_task_for_owner(
        &self,
        task_id: i64,
        lease_owner: &str,
        error_message: &str,
        retry_delay_secs: i64,
        max_attempts: i32,
    ) -> DbResult<bool> {
        self.ensure_scheduler_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let delay_secs = retry_delay_secs.max(1);
        let attempts = max_attempts.max(1);
        let affected = client
            .execute(
                "UPDATE scheduled_tasks
                 SET
                    attempt_count = attempt_count + 1,
                    status = CASE
                        WHEN attempt_count + 1 >= $5 THEN 'failed'
                        ELSE 'retry'
                    END,
                    run_at = CASE
                        WHEN attempt_count + 1 >= $5 THEN run_at
                        ELSE now() + ($4::BIGINT * INTERVAL '1 second')
                    END,
                    last_error = $3,
                    lease_owner = NULL,
                    lease_until = NULL,
                    updated_at = now()
                 WHERE id = $1
                   AND status = 'running'
                   AND lease_owner = $2
                   AND lease_until >= now()",
                &[
                    &task_id,
                    &lease_owner,
                    &error_message,
                    &delay_secs,
                    &attempts,
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected > 0)
    }
}

fn map_scheduled_task_row(row: &tokio_postgres::Row) -> ScheduledTaskRow {
    ScheduledTaskRow {
        id: row.get::<_, i64>("id"),
        task_type: row.get::<_, String>("task_type"),
        payload: row.get::<_, Json<serde_json::Value>>("payload").0,
        status: row.get::<_, String>("status"),
        run_at_unix: row.get::<_, i64>("run_at_unix"),
        attempt_count: row.get::<_, i32>("attempt_count"),
        lease_owner: row.get::<_, Option<String>>("lease_owner"),
        lease_until_unix: row.get::<_, Option<i64>>("lease_until_unix"),
    }
}
