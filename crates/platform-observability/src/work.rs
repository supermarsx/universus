//! What runs without being asked: jobs, clean-ups, loops that wait for work.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::http::{accept_request_id, span, with_new_id};
use crate::metrics::{Counter, Gauge, Histogram};

static RUNS: Counter = Counter::new(
    "universus_job_runs_total",
    "Finished runs of a job, by their result: ok or failed",
    &["task", "result"],
);
static FAILURES_IN_A_ROW: Gauge = Gauge::new(
    "universus_job_failures_in_a_row",
    "Runs of the job that failed since the last one that did not",
    &["task"],
);
static SECONDS: Histogram = Histogram::new(
    "universus_job_seconds",
    "Time a run of a job took",
    &["task"],
);
static LAST_SUCCESS: Gauge = Gauge::new(
    "universus_job_last_success_timestamp_seconds",
    "When a run of the job last succeeded",
    &["task"],
);
static DELAY: Histogram = Histogram::new(
    "universus_job_start_delay_seconds",
    "Time between the moment a run was due and its start",
    &["task"],
);
static LOOP_SEEN: Gauge = Gauge::new(
    "universus_loop_last_seen_timestamp_seconds",
    "When a loop of the service last went round",
    &["loop"],
);
static LOOP_LIMIT: Gauge = Gauge::new(
    "universus_loop_stale_after_seconds",
    "Time without a round after which the loop counts as stopped",
    &["loop"],
);

struct Beat {
    at: Instant,
    stale_after: Duration,
}

static BEATS: Mutex<BTreeMap<String, Beat>> = Mutex::new(BTreeMap::new());

/// Says that a loop is alive. If it does not say so again within `stale_after`,
/// the service is no longer ready. The time must cover the longest round.
pub fn beat(name: &str, stale_after: Duration) {
    LOOP_SEEN.set_to_now(&[name]);
    LOOP_LIMIT.set(&[name], stale_after.as_secs_f64());
    BEATS.lock().unwrap_or_else(PoisonError::into_inner).insert(
        name.to_string(),
        Beat {
            at: Instant::now(),
            stale_after,
        },
    );
}

/// Loops that have stopped.
pub(crate) fn stopped_loops() -> Vec<String> {
    BEATS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|(_, beat)| beat.at.elapsed() > beat.stale_after)
        .map(|(name, _)| name.clone())
        .collect()
}

/// How much later than planned a run starts.
pub fn started_late_by(job: &str, delay: Duration) {
    DELAY.observe(&[job], delay);
}

/// Counts and times one run. Its log lines, and what it asks of other services,
/// carry an id of its own, as a request does.
pub async fn run<T, E>(job: &str, work: impl Future<Output = Result<T, E>>) -> Result<T, E> {
    // Both results exist from the first run on, so that the first failure is seen
    // as a change.
    RUNS.add(&[job, "ok"], 0);
    RUNS.add(&[job, "failed"], 0);
    let start = Instant::now();
    let id = accept_request_id(None);
    let result = with_new_id(span(&id), id, work).await;
    SECONDS.observe(&[job], start.elapsed());
    if result.is_ok() {
        RUNS.add(&[job, "ok"], 1);
        LAST_SUCCESS.set_to_now(&[job]);
        FAILURES_IN_A_ROW.set(&[job], 0.0);
    } else {
        RUNS.add(&[job, "failed"], 1);
        FAILURES_IN_A_ROW.add(&[job], 1.0);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn runs_are_counted_and_have_an_id() {
        let id = run("test_job", async { crate::http::request_id().ok_or(()) }).await;
        assert_eq!(id.unwrap().len(), 32);
        assert_eq!(
            run("test_job", async { Err::<(), _>("no") }).await,
            Err("no")
        );
        started_late_by("test_job", Duration::from_secs(6));
        let text = crate::metrics::render(&[]);
        for expected in [
            "universus_job_runs_total{task=\"test_job\",result=\"ok\"} 1\n",
            "universus_job_runs_total{task=\"test_job\",result=\"failed\"} 1\n",
            "universus_job_failures_in_a_row{task=\"test_job\"} 1\n",
            "universus_job_last_success_timestamp_seconds{task=\"test_job\"} ",
            "universus_job_start_delay_seconds_bucket{task=\"test_job\",le=\"5\"} 0\n",
        ] {
            assert!(text.contains(expected), "{expected}\n{text}");
        }
    }
}
