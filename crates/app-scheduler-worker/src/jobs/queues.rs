//! Building, research and shipyard queues.

use std::time::Duration;

use platform_db::{GameplayCompletion, GameplayCompletionKind, GameplayProcessResult};
use platform_observability::is_stopping;
use tokio::time::{sleep_until, Instant};

use super::{Job, JobContext, JobFuture, ProcessedTask};

const QUEUE_LIMIT_PER_KIND: usize = 100;
const MOST_COMPLETIONS_TOLD: usize = 3 * QUEUE_LIMIT_PER_KIND;
const MIN_INTERVAL_MS: u64 = 10;

pub const JOB: Job = Job {
    task_type: "scheduler.game_loop",
    interval_env: "GAME_LOOP_INTERVAL_SECS",
    default_interval_seconds: 5,
    run: Some(run),
};

// A shard's order lane lives across task leases. Reuse its listener and
// scratch capacity, but never a decision about eligibility or player data.
pub struct QueueWorker {
    buffers: tokio::sync::Mutex<Buffers>,
}

struct Buffers {
    changes: tokio::sync::watch::Receiver<bool>,
    clock: QueueClock,
    ids: Vec<i64>,
}

impl QueueWorker {
    pub fn new(db: &platform_db::Database) -> Self {
        Self {
            buffers: tokio::sync::Mutex::new(Buffers {
                changes: db.watch_gameplay_queues(),
                clock: QueueClock::new(Instant::now(), Vec::new()),
                ids: Vec::new(),
            }),
        }
    }
}

const RECONCILE: Duration = Duration::from_secs(1);

// Never postpone a due check for another notification. The earliest
// configured slot also bounds work when many commits arrive together.
async fn wait_for_work(
    changes: &mut tokio::sync::watch::Receiver<bool>,
    slot: Instant,
    idle_until: Option<Instant>,
    end: Instant,
) {
    if let Some(deadline) = idle_until.filter(|&when| when > slot) {
        tokio::select! {
            _ = changes.changed() => {},
            _ = sleep_until(deadline.min(end)) => return,
        }
    }
    if slot > Instant::now() {
        sleep_until(slot).await;
    }
}

/// Intermediate checks are anchored to the last full pass, not to the
/// duration of each query. A full pass covers every universe and starts a
/// new 250 ms window, including for intervals that do not divide it evenly.
struct QueueClock {
    full: Instant,
    worlds: Vec<WorldCheck>,
}

struct WorldCheck {
    id: i64,
    interval: Duration,
    next: Instant,
}

impl QueueClock {
    fn new(last_full: Instant, intervals: Vec<(i64, u64)>) -> Self {
        let mut clock = Self {
            full: last_full,
            worlds: Vec::new(),
        };
        clock.reset(last_full, intervals);
        clock
    }

    fn reset(&mut self, last_full: Instant, intervals: Vec<(i64, u64)>) {
        self.full = last_full + JobContext::PAUSE;
        self.worlds.clear();
        self.worlds
            .extend(intervals.into_iter().filter_map(|(id, ms)| {
                let interval = Duration::from_millis(ms.max(MIN_INTERVAL_MS));
                if interval >= JobContext::PAUSE {
                    return None;
                }
                Some(WorldCheck {
                    id,
                    interval,
                    next: last_full + interval,
                })
            }));
    }

    fn completed_full(&mut self, now: Instant) {
        self.full = now + JobContext::PAUSE;
        for world in &mut self.worlds {
            world.next = now + world.interval;
        }
    }

    fn next_check(&mut self, now: Instant, end: Instant) -> Option<Instant> {
        if now >= end {
            return None;
        }
        if now >= self.full {
            return Some(now);
        }
        let mut at = self.full;
        for world in &mut self.worlds {
            // Skip every slot crossed during the previous query in one step.
            // Elapsed time is bounded by the current full-pass window.
            if world.next <= now {
                let elapsed = now.duration_since(world.next);
                let slots = elapsed.as_millis() / world.interval.as_millis() + 1;
                world.next += world.interval * slots as u32;
            }
            at = at.min(world.next);
        }
        (at < end).then_some(at)
    }

    /// Include deadlines crossed during sleep in one ordered query. A late
    /// wakeup at the full deadline always takes the regular pass instead.
    fn due(&self, now: Instant, ids: &mut Vec<i64>) {
        ids.clear();
        if now < self.full {
            ids.extend(self.worlds.iter().filter(|w| w.next <= now).map(|w| w.id));
        }
    }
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
        let last_full = Instant::now();
        if let (Some(worker), Some(end)) = (
            context.queues,
            context.look_until.filter(|&end| {
                !is_stopping() && last_full + Duration::from_millis(MIN_INTERVAL_MS) < end
            }),
        ) {
            let intervals = db.precise_queue_intervals().await.map_err(failure)?;
            let mut stop = platform_observability::stopping();
            let mut buffers = worker.buffers.lock().await;
            let Buffers {
                clock,
                changes,
                ids,
            } = &mut *buffers;
            clock.reset(last_full, intervals);
            ids.clear();
            let mut plan = true;
            while !is_stopping() {
                let Some(at) = clock.next_check(Instant::now(), end) else {
                    break;
                };
                // Observe the generation BEFORE reading deadlines. A commit
                // racing the read remains visible to changed(), even if the
                // signal arrives before the timer has been armed.
                let idle_until = if plan && *changes.borrow_and_update() {
                    let started = Instant::now();
                    let delay = db.gameplay_queue_deadline().await.map_err(failure)?;
                    Some(started + delay.unwrap_or(RECONCILE).min(RECONCILE))
                } else {
                    None
                };
                plan = false;
                tokio::select! {
                    _ = stop.wait_for(|stopping| *stopping) => break,
                    _ = wait_for_work(changes, at, idle_until, end) => {},
                }
                let now = Instant::now();
                if is_stopping() || now >= end {
                    break;
                }
                clock.due(now, ids);
                let pass = if now >= clock.full {
                    let pass = db
                        .process_due_gameplay_queues(QUEUE_LIMIT_PER_KIND)
                        .await
                        .map_err(failure)?;
                    clock.completed_full(Instant::now());
                    plan = true;
                    pass
                } else if !ids.is_empty() {
                    db.process_precise_gameplay_queues(QUEUE_LIMIT_PER_KIND, ids)
                        .await
                        .map_err(failure)?
                } else {
                    continue;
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

    #[tokio::test]
    async fn concurrent_changes_wake_once_and_listener_loss_restores_polling() {
        let (sender, mut changes) = tokio::sync::watch::channel(true);
        assert!(*changes.borrow_and_update());
        let slot = Instant::now();
        let later = slot + Duration::from_secs(30);
        for _ in 0..50 {
            sender.send(true).unwrap();
        }
        tokio::time::timeout(
            Duration::from_secs(2),
            wait_for_work(&mut changes, slot, Some(later), later),
        )
        .await
        .unwrap();
        assert!(!changes.has_changed().unwrap());
        sender.send(false).unwrap();
        tokio::time::timeout(
            Duration::from_secs(2),
            wait_for_work(&mut changes, slot, Some(later), later),
        )
        .await
        .unwrap();
        assert!(!*changes.borrow_and_update());
    }

    #[tokio::test]
    async fn idle_wait_respects_deadlines_and_claim_end() {
        let (_sender, mut changes) = tokio::sync::watch::channel(true);
        for (due, end) in [(15, 30000), (30000, 15)] {
            let start = Instant::now();
            let at = |ms| start + Duration::from_millis(ms);
            tokio::time::timeout(
                Duration::from_secs(2),
                wait_for_work(&mut changes, start, Some(at(due)), at(end)),
            )
            .await
            .unwrap();
            assert!(Instant::now() >= at(15));
        }
    }

    #[test]
    fn warm_clock_reuses_capacity_without_leaking_a_previous_policy() {
        let now = Instant::now();
        let mut clock = QueueClock::new(now, vec![(3, 10), (4, 25)]);
        let storage = clock.worlds.as_ptr();
        clock.reset(now, vec![(7, 50)]);
        assert_eq!(storage, clock.worlds.as_ptr());
        let mut ids = vec![3, 4];
        clock.due(now + Duration::from_millis(50), &mut ids);
        assert_eq!(ids, [7]);
    }

    #[test]
    fn intermediate_slots_leave_the_normal_cadence_unchanged() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        for intervals in [vec![], vec![(1, 250)], vec![(2, 25)]] {
            let enabled = intervals == [(2, 25)];
            let mut clock = QueueClock::new(start, intervals);
            let mut now = start;
            let mut normal = Vec::new();
            let mut targeted = Vec::new();
            let mut ids = Vec::new();
            while let Some(next) = clock.next_check(now, at(501)) {
                assert!(next > now);
                now = next;
                clock.due(now, &mut ids);
                if now >= clock.full {
                    assert!(ids.is_empty());
                    normal.push(now);
                    clock.completed_full(now);
                } else {
                    assert_eq!(ids, [2]);
                    targeted.push(now);
                }
            }
            assert_eq!(normal, [at(250), at(500)]);
            let expected: Vec<_> = (1..20)
                .filter(|n| enabled && n % 10 != 0)
                .map(|n| at(n * 25))
                .collect();
            assert_eq!(targeted, expected);
        }
    }

    #[test]
    fn different_intervals_share_one_batch_only_when_due() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut clock = QueueClock::new(start, vec![(3, 10), (4, 25), (7, 50), (9, 25), (11, 250)]);
        let mut ids = Vec::new();
        let mut now = start;
        for (ms, expected) in [
            (10, vec![3]),
            (20, vec![3]),
            (25, vec![4, 9]),
            (30, vec![3]),
            (40, vec![3]),
            (50, vec![3, 4, 7, 9]),
        ] {
            assert_eq!(clock.next_check(now, at(500)), Some(at(ms)));
            now = at(ms);
            clock.due(now, &mut ids);
            assert_eq!(ids, expected);
        }
    }

    #[test]
    fn slow_queries_skip_slots_and_late_wakes_coalesce_without_bursts() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut clock = QueueClock::new(start, vec![(1, 25), (2, 37), (3, 0)]);
        let mut ids = Vec::new();
        assert_eq!(clock.next_check(start, at(10)), None);
        assert_eq!(clock.next_check(start, at(500)), Some(at(10)));
        clock.due(at(38), &mut ids);
        assert_eq!(ids, [1, 2, 3]);
        assert_eq!(clock.next_check(at(84), at(500)), Some(at(90)));
        clock.due(at(90), &mut ids);
        assert_eq!(ids, [3]);
        assert_eq!(clock.next_check(at(240), at(500)), Some(at(250)));
        clock.due(at(251), &mut ids);
        assert!(ids.is_empty());
        assert_eq!(clock.next_check(at(275), at(500)), Some(at(275)));
        assert_eq!(clock.next_check(at(501), at(500)), None);
        clock.completed_full(at(275));
        assert_eq!(clock.next_check(at(275), at(500)), Some(at(285)));
    }
}
