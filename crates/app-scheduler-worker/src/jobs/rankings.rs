//! Rankings: snapshots of the scores. No work yet.

use super::Job;

pub const JOB: Job = Job {
    task_type: "scheduler.rankings",
    interval_env: "RANKINGS_INTERVAL_SECS",
    default_interval_seconds: 900,
    run: None,
};
