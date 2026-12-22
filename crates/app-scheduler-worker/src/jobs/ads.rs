//! Forgets who saw which ad: the limit per player and day needs only today.

use super::{Job, JobContext, JobFuture, ProcessedTask};

pub const JOB: Job = Job {
    task_type: "scheduler.ads",
    interval_env: "ADS_INTERVAL_SECS",
    default_interval_seconds: 600,
    run: Some(run),
};

fn run(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        let forgotten = context
            .database
            .delete_old_ad_views()
            .await
            .map_err(|error| format!("forgetting ad views failed: {error}"))?;
        Ok(ProcessedTask::new(serde_json::json!({
            "kind": "ads_tick",
            "viewsForgotten": forgotten,
            "scheduled": context.payload,
        })))
    })
}
