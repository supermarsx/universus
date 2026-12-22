//! Looks at stored play with the anti-cheat rules and bans where a rule says
//! so. Asks no language model: that only happens when staff want it.
//!
//! It has a lane of its own beside the jobs of the game, and works in slices of
//! less than a second: whichever lane claims a slice is soon free again.

use std::time::Duration;

use super::{Job, JobContext, JobFuture, ProcessedTask};

pub const JOB: Job = Job {
    task_type: "scheduler.anticheat",
    interval_env: "ANTICHEAT_SLICE_INTERVAL_SECS",
    default_interval_seconds: 2,
    run: Some(run),
};

/// After this time a slice starts nothing new.
const SLICE: Duration = Duration::from_millis(300);
/// Seconds from the end of what one pass looked at to the start of the next.
const PASS_INTERVAL_ENV: &str = "ANTICHEAT_INTERVAL_SECS";

fn run(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        let database = context.database;
        let rest = Duration::from_secs(crate::bounded_env(PASS_INTERVAL_ENV, 300_u64, 1)?);
        let slice = database
            .antiabuse_slice(SLICE, rest)
            .await
            .map_err(|error| format!("applying the anti-cheat rules failed: {error}"));
        // Old data goes even if a rule cannot be applied.
        let forgotten = if slice.as_ref().map_or(true, |slice| slice.passes_done > 0) {
            database
                .forget_old_antiabuse_data()
                .await
                .map_err(|error| format!("deleting old anti-cheat data failed: {error}"))?
        } else {
            0
        };
        let slice = slice?;
        let pass = slice.pass;
        if pass.failed > 0 {
            return Err(format!(
                "{} players could not be banned by a rule; the log says why",
                pass.failed
            ));
        }
        Ok(ProcessedTask::new(serde_json::json!({
            "kind": "anticheat_tick",
            "skipped": pass.skipped,
            "passesDone": slice.passes_done,
            "findings": pass.findings,
            "trials": pass.trials,
            "bans": pass.bans,
            "leftOut": pass.left_out,
            "rowsForgotten": forgotten,
            "scheduled": context.payload,
        })))
    })
}
