//! Building, research and shipyard queues.

use platform_db::{GameplayCompletion, GameplayCompletionKind, GameplayProcessResult};

use super::{Job, JobContext, JobFuture, ProcessedTask};

const QUEUE_LIMIT_PER_KIND: usize = 100;

pub const JOB: Job = Job {
    task_type: "scheduler.game_loop",
    interval_env: "GAME_LOOP_INTERVAL_SECS",
    default_interval_seconds: 5,
    run: Some(run),
};

/// The repository works through the queues of all universes: tenant routing
/// guards this call, but the query itself is not limited to one universe.
fn run(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        let result = context
            .database
            .process_due_gameplay_queues(QUEUE_LIMIT_PER_KIND)
            .await
            .map_err(|error| format!("authoritative gameplay processing failed: {error}"))?;
        Ok(ProcessedTask {
            result: gameplay_process_payload(&result, context.payload),
            completions: result.completions,
        })
    })
}

pub fn gameplay_process_payload(
    result: &GameplayProcessResult,
    scheduled_payload: &serde_json::Value,
) -> serde_json::Value {
    let completions = result
        .completions
        .iter()
        .map(gameplay_completion_payload)
        .collect::<Vec<_>>();
    serde_json::json!({
        "kind": "gameplay_queue_tick",
        "counts": {
            "buildings": result.buildings,
            "research": result.research,
            "ships": result.ships,
            "failed": result.failed,
            "completed": completions.len()
        },
        "completions": completions,
        "scheduled": scheduled_payload
    })
}

pub fn gameplay_completion_payload(completion: &GameplayCompletion) -> serde_json::Value {
    serde_json::json!({
        "kind": gameplay_completion_kind(completion.kind),
        "queueId": completion.queue_id,
        "userId": completion.user_id,
        "planetId": completion.planet_id,
        "itemType": completion.item_type,
        "targetLevel": completion.target_level,
        "quantity": completion.quantity,
        "scoreDelta": completion.score_delta
    })
}

pub fn gameplay_completion_kind(kind: GameplayCompletionKind) -> &'static str {
    match kind {
        GameplayCompletionKind::Building => "building",
        GameplayCompletionKind::Research => "research",
        GameplayCompletionKind::Shipyard => "shipyard",
    }
}
