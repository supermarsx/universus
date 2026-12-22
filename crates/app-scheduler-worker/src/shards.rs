//! Shard health. The job only shows that the scheduler runs; it checks no
//! shard yet, and says so.

use crate::jobs::{Job, JobContext, JobFuture, ProcessedTask};

pub const JOB: Job = Job {
    task_type: "scheduler.shard_health",
    interval_env: "SHARD_HEALTH_INTERVAL_SECS",
    default_interval_seconds: 60,
    run: Some(run),
};

fn run(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        Ok(ProcessedTask::new(serde_json::json!({
            "kind": "shard_health_tick",
            "applied": false,
            "payload": context.payload
        })))
    })
}
