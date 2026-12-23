//! Says on every shard that this scheduler works on it. The sharding service
//! and the admin site see from that which copies are at work (SHD-015).

use crate::jobs::{Job, JobContext, JobFuture, ProcessedTask};
use crate::SERVICE_NAME;

pub const JOB: Job = Job {
    task_type: "scheduler.shard_health",
    interval_env: "SHARD_HEALTH_INTERVAL_SECS",
    default_interval_seconds: 60,
    run: Some(run),
};

fn run(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        context
            .database
            .worker_seen(SERVICE_NAME, context.worker_id)
            .await
            .map_err(|error| format!("the heartbeat was not recorded: {error}"))?;
        Ok(ProcessedTask::new(serde_json::json!({
            "kind": "shard_health_tick",
            "applied": true,
            "shardId": context.shard_id,
            "payload": context.payload
        })))
    })
}
