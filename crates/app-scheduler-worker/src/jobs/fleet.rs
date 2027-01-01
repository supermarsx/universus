//! Fleet arrivals, stays and returns.

use std::time::Duration;
use tokio::sync::{watch, Notify};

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
    let mut result = FleetProcessResult::default();
    let mut changes = context.flights.cloned();
    let mut stop = platform_observability::stopping();
    loop {
        // Resolve older impacts before dispatch. During long fleet passes an
        // independent future continues resolving missiles, including when a
        // fleet must wait for one. Never cancel an in-progress impact.
        let mut impacts = resolve_missiles(&context).await;
        let done = Notify::new();
        let fleets = async {
            let pass = context
                .database
                .process_due_fleets_together(
                    context.worker_id,
                    FLEET_PROCESS_LIMIT,
                    context.lease_seconds,
                    context.fleets_at_once,
                )
                .await;
            done.notify_one();
            pass
        };
        let missiles = async {
            loop {
                tokio::select! {
                    biased;
                    _ = done.notified() => break,
                    again = context.look_again() => if !again { break; },
                }
                impacts |= resolve_missiles(&context).await;
            }
        };
        let (pass, ()) = tokio::join!(fleets, missiles);
        let pass =
            pass.map_err(|error| format!("authoritative fleet processing failed: {error}"))?;
        log_failures(&pass);
        let found = pass.arrivals + pass.returns;
        add(&mut result, pass);
        let Some(end) = context.look_until else { break };
        if platform_observability::is_stopping() || Instant::now() >= end {
            break;
        }
        if found >= FLEET_PROCESS_LIMIT {
            continue;
        }
        tokio::select! {
            _ = stop.wait_for(|stopping| *stopping) => break,
            again = next_pass(&context, changes.as_mut(), end, impacts || found > 0) => if !again { break; },
        }
    }
    Ok(ProcessedTask::new(tick_payload(
        kind,
        &result,
        context.payload,
    )))
}

async fn resolve_missiles(context: &JobContext<'_>) -> bool {
    match super::missiles::resolve_due(context.database).await {
        Ok(pass) => pass.resolved > 0,
        Err(error) => {
            tracing::error!(service = SERVICE_NAME, %error, "missiles were not looked at");
            false
        }
    }
}

const RECONCILE: Duration = Duration::from_secs(1);
const BATCH: Duration = Duration::from_millis(25);

async fn next_pass(
    context: &JobContext<'_>,
    changes: Option<&mut watch::Receiver<bool>>,
    end: Instant,
    progressed: bool,
) -> bool {
    let Some(changes) = changes else {
        return context.look_again().await;
    };
    // Mark our own commits seen before the read so a racing commit remains pending.
    let connected = *changes.borrow_and_update();
    if !connected || changes.has_changed().is_err() {
        return context.look_again().await;
    }
    let start = Instant::now();
    let delay = match context.database.flight_deadline().await {
        Ok(delay) => delay,
        Err(error) => {
            tracing::warn!(service = SERVICE_NAME, %error, "using timed fleet checks");
            return context.look_again().await;
        }
    };
    // A landing may have released another due mission at the same place.
    if progressed && delay == Some(Duration::ZERO) {
        return Instant::now() < end && !platform_observability::is_stopping();
    }
    wait_for_flight(changes, start, delay, end).await
}

async fn wait_for_flight(
    changes: &mut watch::Receiver<bool>,
    start: Instant,
    delay: Option<Duration>,
    end: Instant,
) -> bool {
    // A due row can be held, leased or blocked behind another mission.
    // Avoid a zero-delay loop. A later commit can still wake us earlier.
    let delay = match delay {
        Some(d) if d.is_zero() => JobContext::PAUSE,
        Some(d) => d.clamp(BATCH, RECONCILE),
        None => RECONCILE,
    };
    let deadline = (start + delay).min(end);
    tokio::select! {
        _ = tokio::time::sleep_until(deadline) => {},
        _ = changes.changed() => {
            // Fixed window, never restart the timer for another notification.
            tokio::time::sleep_until((start + BATCH).min(deadline)).await;
        }
    }
    Instant::now() < end && !platform_observability::is_stopping()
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

    #[tokio::test]
    async fn flight_signal_coalesces_and_listener_loss_wakes_a_sleeping_lane() {
        let (sender, mut changes) = watch::channel(true);
        for connected in [true, false] {
            let start = Instant::now();
            let end = start + Duration::from_secs(5);
            for _ in 0..50 {
                sender.send(connected).unwrap();
            }
            assert!(tokio::time::timeout(
                Duration::from_millis(800),
                wait_for_flight(&mut changes, start, None, end)
            )
            .await
            .unwrap());
            assert!(start.elapsed() >= BATCH);
            assert!(!changes.has_changed().unwrap());
        }
    }

    #[tokio::test]
    async fn flight_wait_respects_deadlines_and_claim_end_without_spinning() {
        let (_sender, mut changes) = watch::channel(true);
        for (requested, minimum) in [
            (Duration::ZERO, JobContext::PAUSE),
            (Duration::from_millis(1), BATCH),
            (Duration::from_millis(60), Duration::from_millis(60)),
        ] {
            let start = Instant::now();
            assert!(
                wait_for_flight(
                    &mut changes,
                    start,
                    Some(requested),
                    start + Duration::from_secs(5)
                )
                .await
            );
            assert!(start.elapsed() >= minimum);
        }
        let start = Instant::now();
        assert!(!wait_for_flight(&mut changes, start, None, start + BATCH).await);
    }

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
