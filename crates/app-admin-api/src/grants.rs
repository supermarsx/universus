//! Achievements, badges and rewards that staff give to a player, and Dark Matter
//! that waits for a second person (ACT-020, ACT-022).

use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_auth::Permission;
use platform_db::{GameRewardChange, Gift, StaffChange, StaffError, StaffGrantRow, StaffScope};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::achievements::reward_json;
use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::commands::{run, Nothing};
use crate::response::{ok, staff_error};
use crate::state::AppState;

const GIVE: AdminPolicy = AdminPolicy::destructive(Permission::PaymentsRefund);

pub const POLICIES: &[RoutePolicy] = &[
    // Whoever gives needs the choice, also without the right to the catalogue.
    RoutePolicy::new(
        "GET",
        "/api/admin/users/:id/gifts",
        AdminPolicy::private_read(Permission::PaymentsRefund),
    ),
    RoutePolicy::new("POST", "/api/admin/users/:id/achievements/:entry", GIVE),
    RoutePolicy::new("POST", "/api/admin/users/:id/badges/:entry", GIVE),
    RoutePolicy::new("POST", "/api/admin/users/:id/rewards/:entry", GIVE),
    RoutePolicy::new(
        "GET",
        "/api/admin/grants",
        AdminPolicy::private_read(Permission::PaymentsRead),
    ),
    RoutePolicy::new("POST", "/api/admin/grants/:id/decision", GIVE),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/users/:id/gifts", get(gifts))
        .route(
            "/api/admin/users/:id/achievements/:entry",
            post(give_achievement),
        )
        .route("/api/admin/users/:id/badges/:entry", post(give_badge))
        .route("/api/admin/users/:id/rewards/:entry", post(give_reward))
        .route("/api/admin/grants", get(grants))
        .route("/api/admin/grants/:id/decision", post(decide))
}

/// All achievements, badges and rewards, and which of them the player has.
async fn gifts(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
) -> Response {
    let read = async {
        let universe_id = state.database.player_universe(user_id).await?;
        if !staff
            .access
            .allows_in(Permission::PaymentsRefund, universe_id)
        {
            return Err(StaffError::PermissionDenied);
        }
        state
            .database
            .gifts_for(user_id)
            .await
            .map_err(StaffError::Database)
    };
    match read.await {
        Ok(gifts) => ok(json!({
            "achievements": gifts.achievements.iter().map(|row| json!({
                "id": row.id,
                "code": row.code,
                "name": row.name,
                "points": row.points,
                "badge": row.badge_code,
                "reward": row.reward.as_ref().map(reward_json),
                "given": row.unlocked_at_unix.is_some(),
            })).collect::<Vec<_>>(),
            "badges": gifts.badges.iter().map(|row| json!({
                "id": row.id,
                "code": row.code,
                "name": row.name,
                "given": row.earned_at_unix.is_some(),
            })).collect::<Vec<_>>(),
            "rewards": gifts.rewards.iter().map(|row| json!({
                "id": row.id,
                "code": row.code,
                "name": row.name,
                "reward": reward_json(&row.reward),
                "given": row.is_given,
            })).collect::<Vec<_>>(),
        })),
        Err(refused) => staff_error(refused),
    }
}

async fn give(state: AppState, staff: Staff, user_id: i32, gift: Gift, body: Value) -> Response {
    run(&state.database, &staff.actor, body, |_: Nothing| {
        Ok(StaffChange::Reward(GameRewardChange::Give {
            user_id,
            gift,
        }))
    })
    .await
}

async fn give_achievement(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path((user_id, id)): Path<(i32, i32)>,
    Json(body): Json<Value>,
) -> Response {
    give(state, staff, user_id, Gift::Achievement(id), body).await
}

async fn give_badge(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path((user_id, id)): Path<(i32, i32)>,
    Json(body): Json<Value>,
) -> Response {
    give(state, staff, user_id, Gift::Badge(id), body).await
}

async fn give_reward(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path((user_id, id)): Path<(i32, i32)>,
    Json(body): Json<Value>,
) -> Response {
    give(state, staff, user_id, Gift::Reward(id), body).await
}

fn grant_json(row: &StaffGrantRow, staff: &Staff, sole_admin: bool) -> Value {
    let named = |id: i32, name: &Option<String>| json!({ "id": id, "name": name });
    json!({
        "id": row.id,
        "action": row.action,
        "permission": row.permission,
        "change": row.change,
        "entry": row.entry_code,
        "darkMatter": row.dark_matter,
        "openEnded": row.is_open_ended,
        "reason": row.reason,
        "state": row.state,
        "universeId": row.universe_id,
        "player": row.player_id.map(|id| named(id, &row.player_name)),
        "requestedBy": named(row.requested_by, &row.requested_by_name),
        "createdAtUnix": row.created_at_unix,
        "decidedBy": row.decided_by.map(|id| named(id, &row.decided_by_name)),
        "decidedAtUnix": row.decided_at_unix,
        "decisionReason": row.decision_reason,
        "soleAdminMayApprove": sole_admin && row.state == "waiting" && staff.actor.user_id() == Some(row.requested_by),
        "own": staff.actor.user_id() == Some(row.requested_by),
    })
}

/// What waits first, then what was given and decided in the last 30 days.
async fn grants(State(state): State<AppState>, Extension(staff): Extension<Staff>) -> Response {
    let sole_admin = match staff.actor.user_id() {
        Some(id) if state.router.shards().len() == 1 && !staff.actor.is_mcp() => {
            match state.database.sole_staff_admin(id).await {
                Ok(eligible) => eligible,
                Err(refused) => return staff_error(refused),
            }
        }
        _ => false,
    };
    match state.database.staff_grants().await {
        Ok(rows) => ok(json!({ "grants": rows
            .iter()
            .filter(|row| match row.universe_id {
                Some(universe_id) => staff.access.allows_in(Permission::PaymentsRead, universe_id),
                None => matches!(
                    staff.access.scope(Permission::PaymentsRead),
                    Some(StaffScope::Everywhere)
                ),
            })
            .map(|row| grant_json(row, &staff, sole_admin))
            .collect::<Vec<_>>() })),
        Err(refused) => staff_error(refused),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionBody {
    approve: bool,
}

async fn decide(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(grant_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: DecisionBody| {
        if grant_id < 1 {
            return Err(StaffError::NotFound);
        }
        Ok(StaffChange::DecideGrant {
            grant_id,
            approve: body.approve,
            single_shard: state.router.shards().len() == 1,
        })
    })
    .await
}
