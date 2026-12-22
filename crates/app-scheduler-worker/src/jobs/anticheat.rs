//! Looks at stored play with the anti-cheat rules and bans where a rule says
//! so. Asks no language model: that only happens when staff want it.

use super::{Job, JobContext, JobFuture, ProcessedTask};

pub const JOB: Job = Job {
    task_type: "scheduler.anticheat",
    interval_env: "ANTICHEAT_INTERVAL_SECS",
    default_interval_seconds: 300,
    run: Some(run),
};

fn run(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        let database = context.database;
        // Old data goes even if a rule cannot be applied.
        let pass = database.antiabuse_pass().await;
        let forgotten = database.forget_old_antiabuse_data().await;
        let pass =
            pass.map_err(|error| format!("applying the anti-cheat rules failed: {error}"))?;
        Ok(ProcessedTask::new(serde_json::json!({
            "kind": "anticheat_tick",
            "skipped": pass.skipped,
            "findings": pass.findings,
            "trials": pass.trials,
            "bans": pass.bans,
            "rowsForgotten": forgotten
                .map_err(|error| format!("deleting old anti-cheat data failed: {error}"))?,
            "scheduled": context.payload,
        })))
    })
}
