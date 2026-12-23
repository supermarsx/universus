//! Merges of universes that staff have announced or started.

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use platform_db::{Database, UniverseMergePhase};

use super::{Job, JobContext, JobFuture, ProcessedTask};
use crate::SERVICE_NAME;

pub const JOB: Job = Job {
    task_type: "scheduler.universe_merge",
    interval_env: "UNIVERSE_MERGE_INTERVAL_SECS",
    default_interval_seconds: 5,
    run: Some(run),
};

/// Between two steps, so that a merge never takes the database for itself.
const PAUSE: Duration = Duration::from_millis(20);
const PAUSE_AFTER_ERROR: Duration = Duration::from_secs(1);

/// The shards on which this process is at work on a merge. Another process may
/// be as well: the steps themselves exclude each other.
static RUNNING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

struct Running(String);

impl Running {
    fn start(shard_id: &str) -> Option<Self> {
        RUNNING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(shard_id.to_string())
            .then(|| Self(shard_id.to_string()))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.0);
    }
}

/// Goes on with the open merge beside the other jobs, which run one at a time
/// and must not wait for it. After a crash the next tick picks it up again.
fn run(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        let open = context
            .database
            .open_universe_merge()
            .await
            .map_err(|error| format!("universe merge cannot be read: {error}"))?;
        let running = open.as_ref().and_then(|_| Running::start(context.shard_id));
        if let Some(running) = running {
            let database = context.database.clone();
            let work = async move {
                let _running = running;
                advance(&database).await;
            };
            if crate::bool_env("SCHEDULER_RUN_ONCE") {
                work.await;
            } else {
                tokio::spawn(work);
            }
        }
        Ok(ProcessedTask::new(serde_json::json!({
            "kind": "universe_merge_tick",
            "applied": open.is_some(),
            "merge": open.map(|merge| serde_json::json!({
                "mergeId": merge.merge_id, "phase": merge.phase.as_str(),
                "planetsSettled": merge.planets_settled, "rowsMoved": merge.rows_moved,
            })),
            "payload": context.payload
        })))
    })
}

async fn advance(database: &Database) {
    // While a merge is only announced this looks once per tick. When nothing is
    // under way any more, it starts the merge, and the steps follow at once.
    if let Err(error) = database.advance_universe_landing().await {
        tracing::warn!(service = SERVICE_NAME, %error, "a look at an announced merge failed");
    }
    loop {
        match database.advance_universe_merge().await {
            Ok(None) => return,
            Ok(Some(merge)) => {
                if merge.phase == UniverseMergePhase::Done {
                    tracing::info!(
                        service = SERVICE_NAME,
                        merge_id = merge.merge_id,
                        source = merge.source_id,
                        target = merge.target_id,
                        "universe merge complete"
                    );
                    return;
                }
                tokio::time::sleep(PAUSE).await;
            }
            // Recorded with the merge, where staff see it. Ends with `None` once
            // the merge is cancelled.
            Err(error) => {
                tracing::warn!(service = SERVICE_NAME, %error, "a step of a universe merge failed");
                tokio::time::sleep(PAUSE_AFTER_ERROR).await;
            }
        }
    }
}
