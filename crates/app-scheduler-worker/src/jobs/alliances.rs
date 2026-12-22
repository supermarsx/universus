//! Alliance wars that have run their time.

use super::{Job, JobContext, JobFuture, ProcessedTask};

pub const JOB: Job = Job {
    task_type: "scheduler.alliance_wars",
    interval_env: "ALLIANCE_WARS_INTERVAL_SECS",
    default_interval_seconds: 60,
    run: Some(run),
};

fn run(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        let ended = context
            .database
            .end_due_alliance_wars()
            .await
            .map_err(|error| format!("ending due alliance wars failed: {error}"))?;
        Ok(ProcessedTask::new(serde_json::json!({
            "kind": "alliance_wars_tick",
            "ended": ended,
            "scheduled": context.payload
        })))
    })
}
