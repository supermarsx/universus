use super::{Job, JobContext, JobFuture, ProcessedTask};

pub const JOB: Job = Job {
    task_type: "scheduler.storage",
    interval_env: "STORAGE_ALERT_INTERVAL_SECS",
    default_interval_seconds: 15,
    run: Some(run),
};

fn run(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        let checked = context.database.check_storage_alerts(128).await?;
        Ok(ProcessedTask::new(serde_json::json!({
            "kind": "storage_alerts", "checked": checked
        })))
    })
}
