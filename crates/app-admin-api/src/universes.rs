//! Creating, opening, closing and changing universes (ACT-015). A merge, which
//! is planned first, is at the API gateway: `PATCH /api/universe/:id/merge`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, patch};
use axum::{Extension, Json, Router};
use game_universe::{LocalizedText, UniverseState};
use platform_auth::Permission;
use platform_db::{StaffChange, StaffError, UniverseChange};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{missing_step, AdminPolicy, RoutePolicy, Staff};
use crate::commands::{change, run};
use crate::response::{error, ok, staff_error};
use crate::state::AppState;

/// Closing one also asks for a sign-in proof; the change itself checks that.
const MANAGE: AdminPolicy = AdminPolicy::requires(Permission::UniverseManage);

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/places", AdminPolicy::Staff),
    RoutePolicy::new("GET", "/api/admin/universes", MANAGE),
    RoutePolicy::new("POST", "/api/admin/universes", MANAGE),
    RoutePolicy::new("PATCH", "/api/admin/universes/:id", MANAGE),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/places", get(places))
        .route("/api/admin/universes", get(list).post(create))
        .route("/api/admin/universes/:id", patch(update))
}

/// The databases and what is in them, so that a page can ask which one is meant.
/// Names of universes are public, and how many play in them as well.
async fn places(State(state): State<AppState>, Extension(staff): Extension<Staff>) -> Response {
    if let Some(step) = missing_step(&staff.access) {
        return error(StatusCode::FORBIDDEN, step);
    }
    let draining = match state.router.shard_is_draining(&state.shard_id).await {
        Ok(draining) => draining,
        Err(cause) => return staff_error(StaffError::Database(cause.to_string())),
    };
    match state.database.list_universes().await {
        Ok(universes) => ok(json!({
            "shards": [{
                "shardId": state.shard_id,
                "takesUniverses": !draining,
                "players": universes.iter().map(|universe| universe.player_count).sum::<i64>(),
            }],
            "universes": universes.iter().map(|universe| json!({
                "id": universe.id,
                "name": universe.name,
                "state": universe.state.as_str(),
                "mergedInto": universe.merged_into,
                "shardId": state.shard_id,
            })).collect::<Vec<_>>(),
        })),
        Err(cause) => staff_error(StaffError::Database(cause)),
    }
}

/// `servers` is this shard alone. Joined with the others, and named like every
/// row, it says where a new universe can go.
async fn list(State(state): State<AppState>, Extension(staff): Extension<Staff>) -> Response {
    let takes_new = crate::shards::takes_universes(&state).await.is_ok();
    match state.database.list_universes().await {
        Ok(universes) => ok(
            json!({"servers": [{"takesNew": takes_new}], "universes": universes
            .iter()
            .filter(|universe| {
                staff.access.allows_in(Permission::UniverseManage, universe.id)
            })
            .map(|universe| json!({
                "id": universe.id,
                "name": universe.name,
                "state": universe.state.as_str(),
                "speed": universe.speed,
                "fleetSpeedMultiplierMilli": universe.fleet_speed_multiplier_milli,
                "registrationOpen": universe.registration_open,
                "seed": universe.seed,
                "players": universe.player_count,
                "announcement": universe.announcement,
                "maintenanceNotice": universe.maintenance_notice,
                "mergedInto": universe.merged_into,
            }))
            .collect::<Vec<_>>()}),
        ),
        Err(cause) => staff_error(StaffError::Database(cause)),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateBody {
    name: String,
    speed: i64,
    registration_open: bool,
    seed: Option<i64>,
}

async fn create(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    if let Err(refused) = crate::shards::takes_universes(&state).await {
        return staff_error(refused);
    }
    let created = change(&state.database, &staff.actor, body, |body: CreateBody| {
        Ok(StaffChange::CreateUniverse {
            name: body.name,
            speed: body.speed,
            registration_open: body.registration_open,
            seed: body.seed,
        })
    })
    .await;
    match created {
        Ok(answer) => {
            if let Some(id) = answer["createdUniverseId"].as_i64() {
                // It exists now. If this fails, the sharding worker enters it.
                if let Err(cause) = state.router.enter_new_universe(id, &state.shard_id).await {
                    tracing::warn!(%cause, universe_id = id, "a new universe is not in the directory yet");
                }
            }
            ok(answer)
        }
        Err(refused) => staff_error(refused),
    }
}

/// One change at a time, so that the audit log says which.
#[derive(Deserialize)]
#[serde(
    tag = "change",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum UpdateBody {
    Seed {
        seed: i64,
    },
    Speed {
        speed: Option<i64>,
        fleet_speed_multiplier_milli: Option<i64>,
    },
    Registration {
        open: bool,
    },
    Announcement {
        text: LocalizedText,
    },
    State {
        state: String,
        #[serde(default)]
        text: LocalizedText,
    },
}

async fn update(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(universe_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: UpdateBody| {
        Ok(StaffChange::ChangeUniverse {
            universe_id,
            change: match body {
                UpdateBody::Seed { seed } => UniverseChange::Seed(seed),
                UpdateBody::Speed {
                    speed: None,
                    fleet_speed_multiplier_milli: None,
                } => return Err(StaffError::Invalid("speed")),
                UpdateBody::Speed {
                    speed,
                    fleet_speed_multiplier_milli,
                } => UniverseChange::Speed {
                    speed,
                    fleet_speed_multiplier_milli,
                },
                UpdateBody::Registration { open } => UniverseChange::Registration(open),
                UpdateBody::Announcement { text } => UniverseChange::Announcement(text),
                UpdateBody::State { state, text } => UniverseChange::State {
                    next: UniverseState::parse(&state).ok_or(StaffError::Invalid("state"))?,
                    notice: text,
                },
            },
        })
    })
    .await
}
