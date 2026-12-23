//! What follows from staff actions when their time is over.
//!
//! No player waits for this job: a ban that is over ends at the sign-in, and a
//! view that is over shows nothing. It gives the planets their production back
//! and tells the players whose account staff looked at. It also writes down how
//! often an account was refused beyond the entries of its own (ADM-014), and
//! forgets the runs of all jobs that staff no longer look at.

use super::{Job, JobContext, JobFuture, ProcessedTask};

pub const JOB: Job = Job {
    task_type: "scheduler.staff",
    interval_env: "STAFF_INTERVAL_SECS",
    default_interval_seconds: 60,
    run: Some(run),
};

const BATCH: i64 = 200;
/// Far more than all jobs do in the time between two runs of this one.
const RUNS_FORGOTTEN: i64 = 10_000;

fn run(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        let database = context.database;
        // Each part goes on if another fails; the first error is reported.
        let bans = database.end_expired_bans(BATCH).await;
        let told = database.tell_viewed_players(BATCH).await;
        let forgotten = database.delete_old_staff_commands().await;
        let refusals = database.close_staff_refusals(BATCH).await;
        let runs = database.delete_old_scheduled_tasks(RUNS_FORGOTTEN).await;
        let failed = |what: &str, error| format!("{what} failed: {error}");
        Ok(ProcessedTask::new(serde_json::json!({
            "kind": "staff_tick",
            "bansEnded": bans.map_err(|error| failed("ending bans", error))?,
            "playersTold": told.map_err(|error| failed("telling viewed players", error))?,
            "requestsForgotten": forgotten
                .map_err(|error| failed("forgetting old requests", error))?,
            "refusalsSummarised": refusals
                .map_err(|error| failed("summarising refusals", error))?,
            "runsForgotten": runs
                .map_err(|error| format!("forgetting old runs failed: {error}"))?,
            "scheduled": context.payload,
        })))
    })
}
