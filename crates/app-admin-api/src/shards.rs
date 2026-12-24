//! Shards: how they are, draining them, moving universes between them, and
//! their migrations (SHD-015 to SHD-019). Orders are written down here and done
//! by the sharding service.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_auth::Permission;
use platform_db::{
    MoveError, ShardChange, ShardMigrationRun, ShardMove, ShardOverview, StaffChange, StaffError,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::commands::{change, run, Nothing};
use crate::response::{error, ok, staff_error};
use crate::state::AppState;

const READ: AdminPolicy = AdminPolicy::requires(Permission::ServerMigrations);
const CHANGE: AdminPolicy = AdminPolicy::destructive(Permission::ServerMigrations);

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/shards", READ),
    RoutePolicy::new("GET", "/api/admin/shards/move-plan", READ),
    RoutePolicy::new("POST", "/api/admin/shards/moves", CHANGE),
    RoutePolicy::new("GET", "/api/admin/shards/moves/:move_id", READ),
    RoutePolicy::new("POST", "/api/admin/shards/moves/:move_id/cancel", CHANGE),
    RoutePolicy::new("POST", "/api/admin/shards/:shard_id/drain", CHANGE),
    RoutePolicy::new("GET", "/api/admin/shards/:shard_id/migrations", READ),
    RoutePolicy::new("POST", "/api/admin/shards/:shard_id/migrations/run", CHANGE),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/shards", get(list))
        .route("/api/admin/shards/move-plan", get(plan))
        .route("/api/admin/shards/moves", post(start_move))
        .route("/api/admin/shards/moves/:move_id", get(one_move))
        .route("/api/admin/shards/moves/:move_id/cancel", post(cancel_move))
        .route("/api/admin/shards/:shard_id/drain", post(drain))
        .route("/api/admin/shards/:shard_id/migrations", get(migrations))
        .route(
            "/api/admin/shards/:shard_id/migrations/run",
            post(run_migrations),
        )
}

fn move_error(cause: MoveError) -> Response {
    match cause {
        MoveError::Refused(code) if code == "shard_unknown" => {
            error(StatusCode::NOT_FOUND, "shard_unknown")
        }
        MoveError::Refused(code) if code == "universe_unknown" => {
            error(StatusCode::NOT_FOUND, "not_found")
        }
        cause => {
            tracing::error!(%cause, "a question about shards has no answer");
            error(StatusCode::SERVICE_UNAVAILABLE, "shard_unavailable")
        }
    }
}

fn run_json(run: &ShardMigrationRun) -> Value {
    json!({
        "runId": run.id,
        "state": run.state,
        "lastApplied": run.last_applied,
        "error": run.error,
        "requestedAt": run.requested_at_unix,
        "finishedAt": run.finished_at_unix,
    })
}

fn move_json(item: &ShardMove) -> Value {
    json!({
        "moveId": item.id,
        "universeId": item.universe_id,
        "sourceShardId": item.source_shard_id,
        "targetShardId": item.target_shard_id,
        "phase": item.phase.as_str(),
        "rowsCopied": item.rows_copied,
        "rowsTotal": item.rows_total,
        "maintenanceSeconds": item.maintenance_seconds,
        "lastError": item.last_error,
        "failures": item.failures,
        "requestedAt": item.requested_at_unix,
        "updatedAt": item.updated_at_unix,
        "finishedAt": item.finished_at_unix,
        "tables": item.tables,
    })
}

fn shard_json(shard: &ShardOverview, open: Option<&ShardMigrationRun>) -> Value {
    let report = &shard.report;
    let applied = report["applied"].as_array().map_or(0, Vec::len);
    let pending = report["pending"].as_array().map_or(0, Vec::len);
    // Applied last, and of one second the highest. They are listed by number.
    let newest = report["applied"]
        .as_array()
        .and_then(|steps| steps.iter().max_by_key(|step| step["appliedAt"].as_i64()))
        .map(|step| step["name"].clone());
    json!({
        "shardId": shard.shard_id,
        "ordinal": shard.ordinal,
        "first": shard.first,
        "state": if shard.draining { "draining" } else { "active" },
        "answering": shard.answering,
        "latencyMs": shard.latency_ms,
        "universes": report["universes"],
        "players": report["players"],
        "connections": report["connections"],
        "databaseBytes": report["databaseBytes"],
        "lateJobs": report["lateJobs"],
        "oldestLateSeconds": report["oldestLateSeconds"],
        "workers": report["workers"],
        "migration": {
            "applied": applied,
            "name": newest,
            "pending": pending,
            "open": open.map(run_json),
        },
        "measuredAt": shard.measured_at_unix,
    })
}

async fn list(State(state): State<AppState>) -> Response {
    let answer = async {
        let mut shards = Vec::new();
        for shard in state.router.shard_overview().await? {
            let runs = state.router.shard_migration_runs(&shard.shard_id).await?;
            let open = runs.iter().find(|run| run.finished_at_unix.is_none());
            shards.push(shard_json(&shard, open));
        }
        let moves = state.router.universe_moves().await?;
        Ok::<_, MoveError>(json!({
            "shards": shards,
            "moves": moves.iter().map(move_json).collect::<Vec<_>>(),
        }))
    };
    match answer.await {
        Ok(answer) => ok(answer),
        Err(cause) => move_error(cause),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MoveBody {
    universe_id: i64,
    target_shard_id: String,
}

async fn plan(State(state): State<AppState>, Query(query): Query<MoveBody>) -> Response {
    match state
        .router
        .plan_universe_move(query.universe_id, &query.target_shard_id)
        .await
    {
        Ok(plan) => ok(json!({
            "universeId": plan.universe_id,
            "sourceShardId": plan.source_shard_id,
            "targetShardId": plan.target_shard_id,
            "players": plan.players,
            "rows": plan.rows,
            "blockers": plan.blockers.iter().map(|blocker| json!({
                "code": blocker.code,
                "message": blocker.message,
                "count": blocker.count,
                "tables": blocker.tables,
            })).collect::<Vec<_>>(),
        })),
        Err(cause) => move_error(cause),
    }
}

async fn start_move(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    let wanted = match crate::commands::read_command::<MoveBody>(body.clone()) {
        Ok(command) => command.body,
        Err(refused) => return staff_error(refused),
    };
    let blocked = match state
        .router
        .plan_universe_move(wanted.universe_id, &wanted.target_shard_id)
        .await
    {
        Ok(plan) => !plan.blockers.is_empty(),
        Err(cause) => return move_error(cause),
    };
    run(&state.database, &staff.actor, body, |body: MoveBody| {
        Ok(StaffChange::Shards(ShardChange::MoveUniverse {
            universe_id: body.universe_id,
            target_shard_id: body.target_shard_id,
            blocked,
        }))
    })
    .await
}

async fn one_move(State(state): State<AppState>, Path(move_id): Path<i64>) -> Response {
    match state.router.universe_move(move_id).await {
        Ok(Some(item)) => ok(move_json(&item)),
        Ok(None) => error(StatusCode::NOT_FOUND, "not_found"),
        Err(cause) => move_error(cause),
    }
}

async fn cancel_move(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(move_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    let cancelled = change(&state.database, &staff.actor, body, |_: Nothing| {
        Ok(StaffChange::Shards(ShardChange::CancelMove { move_id }))
    });
    match cancelled.await {
        Ok(_) => one_move(State(state), Path(move_id)).await,
        Err(refused) => staff_error(refused),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DrainBody {
    draining: bool,
}

async fn drain(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(shard_id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if state.router.shard(&shard_id).is_none() {
        return error(StatusCode::NOT_FOUND, "shard_unknown");
    }
    run(&state.database, &staff.actor, body, |body: DrainBody| {
        Ok(StaffChange::Shards(ShardChange::Drain {
            shard_id,
            draining: body.draining,
        }))
    })
    .await
}

async fn migrations(State(state): State<AppState>, Path(shard_id): Path<String>) -> Response {
    let answer = async {
        let shard = state
            .router
            .shard_overview()
            .await?
            .into_iter()
            .find(|shard| shard.shard_id == shard_id)
            .ok_or_else(|| MoveError::Refused("shard_unknown".to_string()))?;
        let runs = state.router.shard_migration_runs(&shard_id).await?;
        // Null for a server that has never answered: nobody knows its steps.
        Ok(json!({
            "applied": shard.report["applied"],
            "pending": shard.report["pending"],
            "runs": runs.iter().map(run_json).collect::<Vec<_>>(),
        }))
    };
    match answer.await {
        Ok(answer) => ok(answer),
        Err(cause) => move_error(cause),
    }
}

async fn run_migrations(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(shard_id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if state.router.shard(&shard_id).is_none() {
        return error(StatusCode::NOT_FOUND, "shard_unknown");
    }
    run(&state.database, &staff.actor, body, |_: Nothing| {
        Ok(StaffChange::Shards(ShardChange::RunMigrations { shard_id }))
    })
    .await
}

/// Refuses a new universe on a shard that is being emptied.
pub async fn takes_universes(state: &AppState) -> Result<(), StaffError> {
    match state.router.shard_is_draining(&state.shard_id).await {
        Ok(false) => Ok(()),
        Ok(true) => Err(StaffError::Conflict("shard_draining")),
        Err(cause) => Err(StaffError::Database(cause.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_names_the_step_that_was_applied_last() {
        let name = |applied: Value| {
            let shard = ShardOverview {
                shard_id: "shard-1".to_string(),
                ordinal: 1,
                first: true,
                draining: false,
                answering: true,
                latency_ms: None,
                report: json!({ "applied": applied }),
                measured_at_unix: None,
            };
            shard_json(&shard, None)["migration"]["name"].clone()
        };
        let step = |name: &str, at: i64| json!({ "name": name, "appliedAt": at });
        assert_eq!(
            name(json!([step("1_a", 5), step("2_late", 9), step("3_b", 5)])),
            "2_late"
        );
        // One run applies many in a second, in the order of their numbers.
        assert_eq!(name(json!([step("1_a", 5), step("2_b", 5)])), "2_b");
        assert_eq!(name(Value::Null), Value::Null);
    }
}
