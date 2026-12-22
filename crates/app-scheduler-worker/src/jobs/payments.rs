//! Payments: open and expired purchases. No work yet.

use super::Job;

pub const JOB: Job = Job {
    task_type: "scheduler.payments",
    interval_env: "PAYMENTS_INTERVAL_SECS",
    default_interval_seconds: 60,
    run: None,
};
