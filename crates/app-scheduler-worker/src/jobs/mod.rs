//! The scheduler's jobs, one file each.
//!
//! A job file holds one or more [`Job`] values and the work behind them. To
//! give an empty job its work, set `run` in its own file; nothing else has to
//! change. A job without work is known but never started, so that nothing is
//! recorded as done that was not.

pub mod accounts;
pub mod ads;
pub mod alliances;
pub mod anticheat;
pub mod fleet;
pub mod market;
pub mod merges;
pub mod missiles;
pub mod payments;
pub mod queues;
pub mod rankings;
pub mod staff;
pub mod storage;

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use platform_db::{Database, GameplayCompletion};
use platform_observability::is_stopping;
use tokio::time::Instant;

use crate::shards;

/// What one run of a job may use.
#[derive(Clone, Copy)]
pub struct JobContext<'a> {
    pub database: &'a Database,
    pub queues: Option<&'a queues::QueueWorker>,
    pub flights: Option<&'a tokio::sync::watch::Receiver<bool>>,
    pub shard_id: &'a str,
    /// Payload of the scheduled task, for its result.
    pub payload: &'a serde_json::Value,
    pub worker_id: &'a str,
    pub lease_seconds: i64,
    pub fleets_at_once: usize,
    /// What has to be on time is looked for until then, not only once.
    pub look_until: Option<Instant>,
}

impl JobContext<'_> {
    const PAUSE: Duration = Duration::from_millis(250);

    /// Waits a moment before the next look. False when it is time to end, or the
    /// service was told to stop (WRK-005).
    pub async fn look_again(&self) -> bool {
        match self.look_until {
            Some(end) if !is_stopping() && Instant::now() + Self::PAUSE < end => {
                tokio::time::sleep(Self::PAUSE).await;
                !is_stopping()
            }
            _ => false,
        }
    }
}

#[derive(Debug)]
pub struct ProcessedTask {
    pub result: serde_json::Value,
    pub completions: Vec<GameplayCompletion>,
}

impl ProcessedTask {
    pub fn new(result: serde_json::Value) -> Self {
        Self {
            result,
            completions: Vec::new(),
        }
    }
}

pub type JobFuture<'a> = Pin<Box<dyn Future<Output = Result<ProcessedTask, String>> + Send + 'a>>;

#[derive(Clone, Copy)]
pub struct Job {
    pub task_type: &'static str,
    /// Environment variable with the seconds between two runs.
    pub interval_env: &'static str,
    pub default_interval_seconds: u64,
    /// `None` while the job has no work.
    pub run: Option<for<'a> fn(JobContext<'a>) -> JobFuture<'a>>,
}

/// Every job, in the order in which a single run starts them.
pub const JOBS: [Job; 17] = [
    accounts::VACATIONS,
    queues::JOB,
    fleet::JOB,
    fleet::MOON_DESTROY_JOB,
    missiles::JOB,
    alliances::JOB,
    shards::JOB,
    market::JOB,
    storage::JOB,
    merges::JOB,
    rankings::JOB,
    rankings::ACHIEVEMENTS_JOB,
    payments::JOB,
    anticheat::JOB,
    staff::JOB,
    ads::JOB,
    accounts::JOB,
];

/// Arrivals, which have to be on time.
pub const FLEETS: &str = fleet::JOB.task_type;
/// Buildings, research and units, which have to be on time as well.
pub const ORDERS: &str = queues::JOB.task_type;

/// Whether a job has a lane of its own beside the game, which must not wait for
/// it. All others run one after the other.
pub fn runs_beside_the_game(task_type: &str) -> bool {
    task_type == anticheat::JOB.task_type
}

/// The jobs that have work.
pub fn active_jobs() -> impl Iterator<Item = Job> {
    JOBS.into_iter().filter(|job| job.run.is_some())
}

pub async fn process_task(
    task_type: &str,
    context: JobContext<'_>,
) -> Result<ProcessedTask, String> {
    match JOBS
        .iter()
        .find(|job| job.task_type == task_type)
        .and_then(|job| job.run)
    {
        Some(run) => run(context).await,
        None => Err(format!("unsupported task type: {task_type}")),
    }
}
