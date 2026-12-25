//! What accounts have to be told in good time: the end of the seven days to
//! verify the email address (IDN-005).

use super::{Job, JobContext, JobFuture, ProcessedTask};

pub const JOB: Job = Job {
    task_type: "scheduler.accounts",
    interval_env: "ACCOUNTS_INTERVAL_SECS",
    default_interval_seconds: 600,
    run: Some(run),
};

/// Personal schedules are checked on each shard even if the player is offline.
/// Use a separate cadence from the much less frequent verification reminders.
pub const VACATIONS: Job = Job {
    task_type: "scheduler.vacations",
    interval_env: "VACATIONS_INTERVAL_SECS",
    default_interval_seconds: 5,
    run: Some(vacations),
};

fn vacations(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        let changed = context
            .database
            .process_due_vacations(100)
            .await
            .map_err(|error| format!("vacation schedule failed: {error:?}"))?;
        Ok(ProcessedTask::new(serde_json::json!({
            "kind": "vacations_tick",
            "changed": changed,
            "scheduled": context.payload,
        })))
    })
}

const BATCH: i64 = 500;
const WARNING_DAYS: &str = "VERIFICATION_WARNING_DAYS";

/// How many days before the limit players are told. The limit is seven days
/// after the sign-up.
pub fn warning_days() -> Result<i32, String> {
    parse_warning_days(std::env::var(WARNING_DAYS).ok().as_deref())
}

fn parse_warning_days(value: Option<&str>) -> Result<i32, String> {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        None => Ok(2),
        Some(value) => value
            .parse()
            .ok()
            .filter(|days| (1..=6).contains(days))
            .ok_or_else(|| format!("{WARNING_DAYS} must be a number from 1 to 6")),
    }
}

fn run(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        let warned = context
            .database
            .warn_unverified_accounts(warning_days()?, BATCH)
            .await
            .map_err(|error| format!("warning unverified accounts failed: {error}"))?;
        Ok(ProcessedTask::new(serde_json::json!({
            "kind": "accounts_tick",
            "verificationWarnings": warned,
            "scheduled": context.payload,
        })))
    })
}

#[cfg(test)]
mod tests {
    use super::parse_warning_days;

    #[test]
    fn the_warning_comes_one_to_six_days_before_the_limit() {
        assert_eq!(parse_warning_days(None), Ok(2));
        assert_eq!(parse_warning_days(Some("")), Ok(2));
        assert_eq!(parse_warning_days(Some("6")), Ok(6));
        for wrong in ["0", "7", "-1", "two"] {
            assert!(parse_warning_days(Some(wrong)).is_err(), "{wrong}");
        }
    }
}
