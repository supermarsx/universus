//! Anti-cheat: periodic checks of recorded activity. No work yet.

use super::Job;

pub const JOB: Job = Job {
    task_type: "scheduler.anticheat",
    interval_env: "ANTICHEAT_INTERVAL_SECS",
    default_interval_seconds: 300,
    run: None,
};
