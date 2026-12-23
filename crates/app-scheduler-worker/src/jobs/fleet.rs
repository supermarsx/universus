//! Fleet arrivals, stays and returns.

use std::sync::atomic::{AtomicBool, Ordering};

use platform_db::FleetProcessResult;
use tokio::time::Instant;

use super::{Job, JobContext, JobFuture, ProcessedTask};
use crate::SERVICE_NAME;

const FLEET_PROCESS_LIMIT: usize = 1_000;
const MOST_FLEETS_TOLD: usize = 100;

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
    // Once: other jobs wait for the end of this one. And few at a time: with as
    // many as the other job, fleets could take every connection.
    let context = JobContext {
        look_until: None,
        fleets_at_once: context.fleets_at_once.min(4),
        ..context
    };
    Box::pin(resolve_due_fleets(context, "moon_destroy_tick"))
}

async fn resolve_due_fleets(context: JobContext<'_>, kind: &str) -> Result<ProcessedTask, String> {
    // A fleet waits for missiles that hit its place before it arrives, so they
    // are looked for before and meanwhile.
    resolve_missiles(&context).await;
    let ended = AtomicBool::new(false);
    let fleets = async {
        let result = resolve_fleets(&context).await;
        ended.store(true, Ordering::Relaxed);
        result
    };
    let missiles = async {
        while !ended.load(Ordering::Relaxed) && context.look_again().await {
            resolve_missiles(&context).await;
        }
    };
    let (result, ()) = tokio::join!(fleets, missiles);
    Ok(ProcessedTask::new(tick_payload(
        kind,
        &result?,
        context.payload,
    )))
}

async fn resolve_missiles(context: &JobContext<'_>) {
    if let Err(error) = super::missiles::resolve_due(context.database).await {
        tracing::error!(service = SERVICE_NAME, %error, "missiles were not looked at");
    }
}

async fn resolve_fleets(context: &JobContext<'_>) -> Result<FleetProcessResult, String> {
    let mut result = FleetProcessResult::default();
    loop {
        let pass = context
            .database
            .process_due_fleets_together(
                context.worker_id,
                FLEET_PROCESS_LIMIT,
                context.lease_seconds,
                context.fleets_at_once,
            )
            .await
            .map_err(|error| format!("authoritative fleet processing failed: {error}"))?;
        log_failures(&pass);
        let found = pass.arrivals + pass.returns;
        add(&mut result, pass);
        // After an outage there is more, and it is late already.
        let more = found >= FLEET_PROCESS_LIMIT
            && !platform_observability::is_stopping()
            && context.look_until.is_some_and(|end| Instant::now() < end);
        if !more && !context.look_again().await {
            break;
        }
    }
    Ok(result)
}

fn add(sum: &mut FleetProcessResult, pass: FleetProcessResult) {
    sum.arrivals += pass.arrivals;
    sum.returns += pass.returns;
    sum.skipped += pass.skipped;
    sum.failed += pass.failed;
    sum.gave_up += pass.gave_up;
    // An event has a largest size. The counts are complete.
    let room = MOST_FLEETS_TOLD.saturating_sub(sum.fleet_ids.len());
    sum.fleet_ids.extend(pass.fleet_ids.into_iter().take(room));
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
