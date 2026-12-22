//! Marketplace: expired offers and deliveries. No work yet.

use super::Job;

pub const JOB: Job = Job {
    task_type: "scheduler.market",
    interval_env: "MARKET_INTERVAL_SECS",
    default_interval_seconds: 60,
    run: None,
};
