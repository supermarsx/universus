//! Fleet arrivals, stays and returns.

use platform_db::FleetProcessResult;

use super::{Job, JobContext, JobFuture, ProcessedTask};
use crate::SERVICE_NAME;

const FLEET_PROCESS_LIMIT: usize = 100;

pub const JOB: Job = Job {
    task_type: "scheduler.fleet",
    interval_env: "FLEET_SCHEDULER_INTERVAL_SECS",
    default_interval_seconds: 10,
    run: Some(run_fleets),
};

fn run_fleets(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(resolve_due_fleets(context, "fleet_tick"))
}

/// Moon destruction is an ordinary fleet mission. Both jobs may wake the same
/// resolver; leases and phase checks make simultaneous runs safe.
pub const MOON_DESTROY_JOB: Job = Job {
    task_type: "scheduler.moon_destroy",
    interval_env: "MOON_DESTROY_INTERVAL_SECS",
    default_interval_seconds: 10,
    run: Some(run_moon_destroy),
};

fn run_moon_destroy(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(resolve_due_fleets(context, "moon_destroy_tick"))
}

async fn resolve_due_fleets(context: JobContext<'_>, kind: &str) -> Result<ProcessedTask, String> {
    let result = context
        .database
        .process_due_fleet_missions(
            context.worker_id,
            FLEET_PROCESS_LIMIT,
            context.lease_seconds,
        )
        .await
        .map_err(|error| format!("authoritative fleet processing failed: {error}"))?;
    log_failures(&result);
    Ok(ProcessedTask::new(tick_payload(
        kind,
        &result,
        context.payload,
    )))
}

/// The fleets themselves are retried by the repository; this is for whoever
/// has to find out why.
fn log_failures(result: &FleetProcessResult) {
    for error in &result.errors {
        tracing::error!(service = SERVICE_NAME, %error, "fleet could not be resolved");
    }
    if result.gave_up > 0 {
        tracing::error!(
            service = SERVICE_NAME,
            gave_up = result.gave_up,
            "fleets used up their attempts"
        );
    }
}

/// Without the error texts: this result is also published as an event.
fn tick_payload(
    kind: &str,
    result: &FleetProcessResult,
    payload: &serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "kind": kind,
        "applied": true,
        "counts": {
            "arrivals": result.arrivals,
            "returns": result.returns,
            "skipped": result.skipped,
            "failed": result.failed,
            "gaveUp": result.gave_up
        },
        "fleetIds": result.fleet_ids,
        "payload": payload
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tick_reports_failures_as_numbers_only() {
        let result = FleetProcessResult {
            arrivals: 2,
            failed: 1,
            gave_up: 1,
            errors: vec!["fleet 7: database error 42P01".to_string()],
            ..FleetProcessResult::default()
        };
        let payload = tick_payload("fleet_tick", &result, &serde_json::json!({}));
        assert_eq!(payload["counts"]["arrivals"], 2);
        assert_eq!(payload["counts"]["failed"], 1);
        assert_eq!(payload["counts"]["gaveUp"], 1);
        assert!(!payload.to_string().contains("42P01"));
    }
}
