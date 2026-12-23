//! Impacts of interplanetary missiles.

use platform_db::{Database, MissileProcessResult};

use super::{Job, JobContext, JobFuture, ProcessedTask};
use crate::SERVICE_NAME;

const MISSILE_PROCESS_LIMIT: usize = 100;

pub const JOB: Job = Job {
    task_type: "scheduler.missiles",
    interval_env: "MISSILE_SCHEDULER_INTERVAL_SECS",
    default_interval_seconds: 10,
    run: Some(run),
};

/// Fleets that land at the same place later wait for this, so their job does it
/// as well. Each attack is locked while it is resolved.
pub(super) async fn resolve_due(database: &Database) -> Result<MissileProcessResult, String> {
    let result = database
        .process_due_missile_attacks(MISSILE_PROCESS_LIMIT)
        .await
        .map_err(|error| format!("missile processing failed: {error}"))?;
    // The attacks themselves are retried; this is for whoever has to find out why.
    for error in &result.errors {
        tracing::error!(service = SERVICE_NAME, %error, "missile attack could not be resolved");
    }
    Ok(result)
}

fn run(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        let result = resolve_due(context.database).await?;
        // Without the error texts: this result is also published as an event.
        Ok(ProcessedTask::new(serde_json::json!({
            "kind": "missile_tick",
            "applied": true,
            "counts": {
                "resolved": result.resolved,
                "skipped": result.skipped,
                "failed": result.failed,
                "gaveUp": result.gave_up
            },
            "missileAttackIds": result.attack_ids,
            "payload": context.payload
        })))
    })
}
