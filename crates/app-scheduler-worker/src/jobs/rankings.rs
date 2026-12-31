//! Rankings and achievements: what players did, seasons, the daily snapshot
//! and the nightly check of all scores.

use super::{Job, JobContext, JobFuture, ProcessedTask};

/// Often, because players wait for what they earned.
pub const ACHIEVEMENTS_JOB: Job = Job {
    task_type: "scheduler.achievements",
    interval_env: "ACHIEVEMENTS_INTERVAL_SECS",
    default_interval_seconds: 10,
    run: Some(run_achievements),
};

/// Its daily parts look for themselves whether today's is done.
pub const JOB: Job = Job {
    task_type: "scheduler.rankings",
    interval_env: "RANKINGS_INTERVAL_SECS",
    default_interval_seconds: 900,
    run: Some(run_rankings),
};

fn run_achievements(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        let changed = context
            .database
            .refresh_event_conditions()
            .await
            .map_err(|error| format!("event conditions failed: {error}"))?;
        let seasons = context
            .database
            .advance_seasons()
            .await
            .map_err(|error| format!("seasons failed: {error}"))?;
        let run = context
            .database
            .process_achievements()
            .await
            .map_err(|error| format!("achievements failed: {error}"))?;
        Ok(ProcessedTask::new(serde_json::json!({
            "kind": "achievements_tick",
            "eventTransitions": changed,
            "players": run.players,
            "unlocked": run.unlocked,
            "failed": run.failed + seasons.failed,
            "seasonsClosed": seasons.closed,
            "seasonRewardsPaid": seasons.rewards_paid,
            "scheduled": context.payload
        })))
    })
}

fn run_rankings(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        let database = context.database;
        let snapshot_rows = database
            .take_ranking_snapshot()
            .await
            .map_err(|error| format!("ranking snapshot failed: {error}"))?;
        let check = database
            .check_scores()
            .await
            .map_err(|error| format!("score check failed: {error}"))?;
        let differences = check.as_ref().map(|check| check.differences.len());
        if differences.is_some_and(|count| count > 0) {
            tracing::warn!(differences, "stored scores differ from what players own");
        }
        let past = database
            .process_past_achievements()
            .await
            .map_err(|error| format!("achievements for the past failed: {error}"))?;
        let deleted_events = database
            .delete_old_player_events()
            .await
            .map_err(|error| format!("deleting old player events failed: {error}"))?;
        Ok(ProcessedTask::new(serde_json::json!({
            "kind": "rankings_tick",
            "snapshotRows": snapshot_rows,
            "scoresChecked": check.map(|check| check.players),
            "scoreDifferences": differences,
            "pastAchievementsUnlocked": past.unlocked,
            "pastAchievementsFailed": past.failed,
            "deletedEvents": deleted_events,
            "scheduled": context.payload
        })))
    })
}
