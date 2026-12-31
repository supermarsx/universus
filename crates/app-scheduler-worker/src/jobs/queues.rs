//! Building, research and shipyard queues.

use std::time::Duration;

use platform_db::{GameplayCompletion, GameplayCompletionKind, GameplayProcessResult};
use platform_observability::is_stopping;
use tokio::time::{sleep_until, Instant};

use super::{Job, JobContext, JobFuture, ProcessedTask};

const QUEUE_LIMIT_PER_KIND: usize = 100;
const MOST_COMPLETIONS_TOLD: usize = 3 * QUEUE_LIMIT_PER_KIND;
const PRECISE_PAUSE: Duration = Duration::from_millis(25);

pub const JOB: Job = Job {
    task_type: "scheduler.game_loop",
    interval_env: "GAME_LOOP_INTERVAL_SECS",
    default_interval_seconds: 5,
    run: Some(run),
};

/// Anchor the intermediate slots to the last full pass. If a query runs
/// long, skip missed slots rather than issuing a burst of catch-up queries.
fn next_check(
    last_full: Instant,
    now: Instant,
    until: Option<Instant>,
    precise: bool,
) -> Option<Instant> {
    let end = until?;
    let regular = last_full + JobContext::PAUSE;
    let at = if now >= regular {
        now
    } else if precise {
        let elapsed = now.duration_since(last_full);
        let slot = (elapsed.as_millis() / PRECISE_PAUSE.as_millis()) as u32 + 1;
        (last_full + PRECISE_PAUSE * slot).min(regular)
    } else {
        regular
    };
    (at < end).then_some(at)
}

/// Always run the full shard pass first. Only a job with time to look
/// again needs to read the shard's opt-ins, once for this claimed task.
fn run(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        let db = context.database;
        let failure = |error| format!("authoritative gameplay processing failed: {error}");
        let mut result = db
            .process_due_gameplay_queues(QUEUE_LIMIT_PER_KIND)
            .await
            .map_err(failure)?;
        result.completions.truncate(MOST_COMPLETIONS_TOLD);
        let mut last_full = Instant::now();
        if !is_stopping() && next_check(last_full, last_full, context.look_until, true).is_some() {
            let ids = db.precise_queue_universes().await.map_err(failure)?;
            let precise = !ids.is_empty();
            while !is_stopping() {
                let Some(at) = next_check(last_full, Instant::now(), context.look_until, precise)
                else {
                    break;
                };
                sleep_until(at).await;
                let now = Instant::now();
                if is_stopping() || context.look_until.is_none_or(|end| now >= end) {
                    break;
                }
                // A late wakeup must never let a targeted pass displace a full one.
                let pass = if precise && now < last_full + JobContext::PAUSE {
                    db.process_precise_gameplay_queues(QUEUE_LIMIT_PER_KIND, &ids)
                        .await
                        .map_err(failure)?
                } else {
                    let pass = db
                        .process_due_gameplay_queues(QUEUE_LIMIT_PER_KIND)
                        .await
                        .map_err(failure)?;
                    last_full = Instant::now();
                    pass
                };
                result.buildings += pass.buildings;
                result.research += pass.research;
                result.ships += pass.ships;
                result.failed += pass.failed;
                // An event has a largest size. The counts are complete.
                let room = MOST_COMPLETIONS_TOLD.saturating_sub(result.completions.len());
                result
                    .completions
                    .extend(pass.completions.into_iter().take(room));
            }
        }
        Ok(ProcessedTask {
            result: gameplay_process_payload(&result, context.payload),
            completions: result.completions,
        })
    })
}

pub fn gameplay_process_payload(
    result: &GameplayProcessResult,
    scheduled_payload: &serde_json::Value,
) -> serde_json::Value {
    let completions = result
        .completions
        .iter()
        .map(gameplay_completion_payload)
        .collect::<Vec<_>>();
    serde_json::json!({
        "kind": "gameplay_queue_tick",
        "counts": {
            "buildings": result.buildings,
            "research": result.research,
            "ships": result.ships,
            "failed": result.failed,
            "completed": completions.len()
        },
        "completions": completions,
        "scheduled": scheduled_payload
    })
}

pub fn gameplay_completion_payload(completion: &GameplayCompletion) -> serde_json::Value {
    serde_json::json!({
        "kind": gameplay_completion_kind(completion.kind),
        "queueId": completion.queue_id,
        "userId": completion.user_id,
        "planetId": completion.planet_id,
        "itemType": completion.item_type,
        "targetLevel": completion.target_level,
        "isDemolition": completion.is_demolition,
        "quantity": completion.quantity,
        "scoreDelta": completion.score_delta
    })
}

pub fn gameplay_completion_kind(kind: GameplayCompletionKind) -> &'static str {
    match kind {
        GameplayCompletionKind::Building => "building",
        GameplayCompletionKind::Research => "research",
        GameplayCompletionKind::Shipyard => "shipyard",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intermediate_slots_leave_the_normal_cadence_unchanged() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let end = Some(at(501));
        for precise in [false, true] {
            let mut now = start;
            let mut full = start;
            let mut normal = Vec::new();
            let mut targeted = Vec::new();
            while let Some(next) = next_check(full, now, end, precise) {
                assert!(next > now);
                now = next;
                if precise && now < full + JobContext::PAUSE {
                    targeted.push(now);
                } else {
                    full = now;
                    normal.push(now);
                }
            }
            assert_eq!(normal, [at(250), at(500)]);
            let expected: Vec<_> = (1..20)
                .filter(|n| precise && n % 10 != 0)
                .map(|n| at(n * 25))
                .collect();
            assert_eq!(targeted, expected);
        }
    }

    #[test]
    fn skip_missed_slots_and_never_schedule_at_or_beyond_the_deadline() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let end = Some(at(500));
        assert_eq!(next_check(start, start, None, true), None);
        assert_eq!(next_check(start, start, Some(at(25)), true), None);
        assert_eq!(next_check(start, start, Some(at(250)), false), None);
        assert_eq!(next_check(start, at(84), end, true), Some(at(100)));
        assert_eq!(next_check(start, at(225), end, true), Some(at(250)));
        assert_eq!(next_check(start, at(275), end, true), Some(at(275)));
        assert_eq!(next_check(start, at(501), end, true), None);
    }
}
