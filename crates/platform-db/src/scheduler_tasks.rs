//! Scheduled task queue with owner leases. Every claim raises the number of the
//! task (its fence), and only the latest claim may record how the task ended.

use tokio_postgres::types::Json;

use crate::cached::Cached;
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
    /// Number of this claim.
    pub fence: i64,
}

#[derive(Clone)]
pub struct ScheduledTaskCreateInput {
    pub task_type: String,
    pub payload: serde_json::Value,
    pub run_at_unix: i64,
    pub task_key: Option<String>,
}

impl Database {
    pub async fn enqueue_scheduled_task(
        &self,
        input: ScheduledTaskCreateInput,
    ) -> DbResult<ScheduledTaskRow> {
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
                    END AS lease_until_unix,
                    fence",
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
        self.claim_tasks(worker_id, None, limit, lease_seconds)
            .await
    }

    /// Only tasks of these types, for a worker that does not do the others.
    pub async fn claim_due_scheduled_tasks_of(
        &self,
        worker_id: &str,
        task_types: &[&str],
        limit: i64,
        lease_seconds: i64,
    ) -> DbResult<Vec<ScheduledTaskRow>> {
        self.claim_tasks(worker_id, Some(task_types), limit, lease_seconds)
            .await
    }

    async fn claim_tasks(
        &self,
        worker_id: &str,
        task_types: Option<&[&str]>,
        limit: i64,
        lease_seconds: i64,
    ) -> DbResult<Vec<ScheduledTaskRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let safe_limit = limit.clamp(1, 500);
        let safe_lease = lease_seconds.max(5);
        // PostgreSQL keeps the candidate locks through the UPDATE in this
        // single statement. An explicit BEGIN and COMMIT add two trips per poll.
        let rows = client
            .query(
                "WITH candidates AS (
                    SELECT id
                    FROM scheduled_tasks
                    WHERE status IN ('queued', 'retry', 'running')
                      AND run_at <= now()
                      AND (lease_until IS NULL OR lease_until < now())
                      AND ($4::TEXT[] IS NULL OR task_type = ANY ($4))
                    ORDER BY run_at ASC, id ASC
                    FOR UPDATE SKIP LOCKED
                    LIMIT $1
                )
                UPDATE scheduled_tasks t
                SET
                    status = 'running',
                    lease_owner = $2,
                    lease_until = now() + ($3::BIGINT * INTERVAL '1 second'),
                    fence = t.fence + 1,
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
                    END AS lease_until_unix,
                    t.fence",
                &[&safe_limit, &worker_id, &safe_lease, &task_types],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows
            .into_iter()
            .map(|row| map_scheduled_task_row(&row))
            .collect())
    }

    /// Forgets tasks that were done more than a day ago. Some jobs run every
    /// second, and each run is a row. Failed ones stay, for staff to look at.
    pub async fn delete_old_scheduled_tasks(&self, limit: i64) -> DbResult<u64> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute(
                "DELETE FROM scheduled_tasks WHERE id IN (
                    SELECT id FROM scheduled_tasks
                    WHERE status = 'completed' AND run_at < now() - INTERVAL '1 day'
                    ORDER BY run_at LIMIT $1)",
                &[&limit],
            )
            .await
            .map_err(|error| error.to_string())
    }

    /// Complete by id for legacy callers that do not participate in leases.
    /// Lease-based workers must use `complete_scheduled_task_for_owner`.
    pub async fn complete_scheduled_task(&self, task_id: i64) -> DbResult<bool> {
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

    /// Records that a claimed task is done. `false` if somebody else claimed it
    /// since: then this worker was too late, and nothing is recorded.
    pub async fn complete_claimed_task(&self, task: &ScheduledTaskRow) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "UPDATE scheduled_tasks
                 SET status = 'completed', lease_owner = NULL, lease_until = NULL,
                     completed_at = now(), updated_at = now()
                 WHERE id = $1 AND status = 'running' AND fence = $2",
                &[&task.id, &task.fence],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected > 0)
    }

    /// Records that a claimed task failed, like [`Self::complete_claimed_task`].
    pub async fn fail_claimed_task(
        &self,
        task: &ScheduledTaskRow,
        error_message: &str,
        retry_delay_secs: i64,
        max_attempts: i32,
    ) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "UPDATE scheduled_tasks
                 SET attempt_count = attempt_count + 1,
                     status = CASE WHEN attempt_count + 1 >= $5 THEN 'failed' ELSE 'retry' END,
                     run_at = CASE WHEN attempt_count + 1 >= $5 THEN run_at
                                   ELSE now() + ($4::BIGINT * INTERVAL '1 second') END,
                     last_error = $3, lease_owner = NULL, lease_until = NULL, updated_at = now()
                 WHERE id = $1 AND status = 'running' AND fence = $2",
                &[
                    &task.id,
                    &task.fence,
                    &error_message,
                    &retry_delay_secs.max(1),
                    &max_attempts.max(1),
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected > 0)
    }

    /// More time for a claimed task. `false` if somebody else claimed it since.
    pub async fn renew_claimed_task(
        &self,
        task: &ScheduledTaskRow,
        lease_seconds: i64,
    ) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "UPDATE scheduled_tasks
                 SET lease_until = now() + ($3::BIGINT * INTERVAL '1 second')
                 WHERE id = $1 AND status = 'running' AND fence = $2",
                &[&task.id, &task.fence, &lease_seconds.max(5)],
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
        fence: row.get::<_, i64>("fence"),
    }
}
