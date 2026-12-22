//! Marketplace listings that have expired, or whose seller is banned or erased.
//! Deliveries are fleets, so `scheduler.fleet` resolves them.

use super::{Job, JobContext, JobFuture, ProcessedTask};

pub const JOB: Job = Job {
    task_type: "scheduler.market",
    interval_env: "MARKET_INTERVAL_SECS",
    default_interval_seconds: 60,
    run: Some(run),
};

fn run(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        let sweep = context
            .database
            .end_due_market_listings()
            .await
            .map_err(|error| format!("ending due market listings failed: {error}"))?;
        // The others have ended. This makes the task fail where staff see it.
        if !sweep.errors.is_empty() {
            return Err(format!(
                "{} market listings could not be ended: {}",
                sweep.errors.len(),
                sweep.errors.join("; ")
            ));
        }
        Ok(ProcessedTask::new(serde_json::json!({
            "kind": "market_tick",
            "expired": sweep.expired,
            "cancelled": sweep.cancelled,
            "scheduled": context.payload
        })))
    })
}
