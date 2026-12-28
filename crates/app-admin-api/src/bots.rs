//! Computer players for staff (BOT-003, BOT-010). They are played by
//! `app-bot-api`; here they are made, changed, paused and removed.

use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::routing::{get, patch, post};
use axum::{Extension, Json, Router};
use platform_auth::Permission;
use platform_db::{BotChange, BotScope, NewBots, StaffChange, StaffError};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::commands::{run, Nothing};
use crate::response::{ok, staff_error};
use crate::state::AppState;

const MANAGE: AdminPolicy = AdminPolicy::requires(Permission::BotManage);

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/bots", MANAGE),
    RoutePolicy::new(
        "POST",
        "/api/admin/bots",
        AdminPolicy::requires(Permission::UniverseGenerateBots),
    ),
    RoutePolicy::new("GET", "/api/admin/bots/overview", MANAGE),
    RoutePolicy::new("POST", "/api/admin/bots/pause", MANAGE),
    // The change itself also asks for a sign-in proof of the last minutes.
    RoutePolicy::new("POST", "/api/admin/bots/remove", MANAGE),
    RoutePolicy::new(
        "PATCH",
        "/api/admin/bots/:id",
        AdminPolicy::requires(Permission::BotConfig),
    ),
    RoutePolicy::new("GET", "/api/admin/bots/:id/turns", MANAGE),
    RoutePolicy::new("POST", "/api/admin/bots/:id/pause", MANAGE),
    RoutePolicy::new("POST", "/api/admin/bots/:id/resume", MANAGE),
    RoutePolicy::new("POST", "/api/admin/bots/:id/remove", MANAGE),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/bots", get(list).post(create))
        .route("/api/admin/bots/overview", get(overview))
        .route("/api/admin/bots/pause", post(pause_many))
        .route("/api/admin/bots/remove", post(remove_many))
        .route("/api/admin/bots/:id", patch(configure))
        .route("/api/admin/bots/:id/turns", get(turns))
        .route("/api/admin/bots/:id/pause", post(pause_one))
        .route("/api/admin/bots/:id/resume", post(resume_one))
        .route("/api/admin/bots/:id/remove", post(remove_one))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ListQuery {
    universe_id: Option<i64>,
    state: Option<String>,
    #[serde(default)]
    after: i32,
    limit: Option<i64>,
}

async fn list(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<ListQuery>,
) -> Response {
    let known = ["active", "paused", "removing", "removed"];
    if query
        .state
        .as_deref()
        .is_some_and(|state| !known.contains(&state))
    {
        return staff_error(StaffError::Invalid("state"));
    }
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let bots = match state
        .database
        .list_bots(
            query.universe_id,
            query.state.as_deref(),
            query.after,
            limit,
        )
        .await
    {
        Ok(bots) => bots,
        Err(cause) => return staff_error(StaffError::Database(cause)),
    };
    let candidates: Vec<_> = bots
        .iter()
        .filter(|bot| {
            matches!(bot.state.as_str(), "active" | "paused")
                && staff
                    .access
                    .allows_in(Permission::BotManage, bot.universe_id)
                && staff
                    .access
                    .allows_in(Permission::UserImpersonate, bot.universe_id)
        })
        .map(|bot| bot.user_id)
        .collect();
    let eligible = match state
        .database
        .staff_view_targets(&staff.actor, &candidates)
        .await
    {
        Ok(ids) => ids,
        Err(error) => return staff_error(error),
    };
    // The next page starts behind the last one read, also if it is not shown.
    let next = (bots.len() as i64 == limit)
        .then(|| bots.last().map(|bot| bot.user_id))
        .flatten();
    ok(json!({
        "nextAfter": next,
        "bots": bots
            .iter()
            .filter(|bot| staff.access.allows_in(Permission::BotManage, bot.universe_id))
            .map(|bot| json!({
                "id": bot.user_id,
                "canViewGame":eligible.contains(&bot.user_id),
                "username": bot.username,
                "showBadge": bot.show_badge,
                "universeId": bot.universe_id,
                "personality": bot.personality,
                "difficulty": bot.difficulty,
                "activeFromHour": bot.active_from_hour,
                "activeHours": bot.active_hours,
                "actionsPerHour": bot.actions_per_hour,
                "capabilities": bot.capabilities,
                "state": bot.state,
                "score": bot.score,
                "planets": bot.planets,
                "worlds": bot.worlds,
                "turns": bot.turns,
                "nextTurnAt": bot.next_turn_at_unix,
                "lastTurnAt": bot.last_turn_at_unix,
                "failures": bot.failures,
                "lastError": bot.last_error,
            }))
            .collect::<Vec<_>>(),
    }))
}

async fn overview(State(state): State<AppState>, Extension(staff): Extension<Staff>) -> Response {
    match state.database.bot_overview().await {
        Ok((enabled, universes)) => ok(json!({
            "enabled": enabled,
            "universes": universes
                .iter()
                .filter(|one| staff.access.allows_in(Permission::BotManage, one.universe_id))
                .map(|one| json!({
                    "universeId": one.universe_id,
                    "name": one.name,
                    "enabled": one.enabled,
                    "paused": one.paused,
                    "active": one.active,
                    "pausedBots": one.bots_paused,
                    "removing": one.removing,
                    "late": one.late,
                    "failing": one.failing,
                    "turnsLastHour": one.turns_last_hour,
                }))
                .collect::<Vec<_>>(),
        })),
        Err(cause) => staff_error(StaffError::Database(cause)),
    }
}

async fn turns(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(bot_id): Path<i32>,
) -> Response {
    match state.database.bot_turns(bot_id, 100).await {
        Ok(Some((universe_id, turns)))
            if staff.access.allows_in(Permission::BotManage, universe_id) =>
        {
            ok(json!({"turns": turns
                .iter()
                .map(|turn| json!({
                    "turn": turn.turn,
                    "kind": turn.kind,
                    "action": turn.action,
                    "why": turn.why,
                    "state": turn.state,
                    "detail": turn.detail,
                    "at": turn.created_at_unix,
                }))
                .collect::<Vec<_>>()}))
        }
        Ok(_) => staff_error(StaffError::NotFound),
        Err(cause) => staff_error(StaffError::Database(cause)),
    }
}

fn balanced_difficulty() -> i16 {
    5
}

fn whole_day() -> i16 {
    24
}

fn usual_pace() -> i16 {
    6
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateBody {
    #[serde(default)]
    usernames: Vec<String>,
    #[serde(default)]
    exact_usernames: bool,
    #[serde(default)]
    planet_names: Vec<String>,
    #[serde(default)]
    stagger_hours: i16,
    universe_id: i64,
    count: i32,
    personality: Option<String>,
    #[serde(default = "balanced_difficulty")]
    difficulty: i16,
    #[serde(default)]
    active_from_hour: i16,
    #[serde(default = "whole_day")]
    active_hours: i16,
    #[serde(default = "usual_pace")]
    actions_per_hour: i16,
    capabilities: Option<Value>,
    show_badge: Option<bool>,
}

async fn create(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: CreateBody| {
        Ok(StaffChange::CreateBots {
            universe_id: body.universe_id,
            count: body.count,
            settings: NewBots {
                capabilities: body.capabilities,
                show_badge: body.show_badge.unwrap_or(true),
                usernames: body.usernames,
                exact_usernames: body.exact_usernames,
                planet_names: body.planet_names,
                stagger_hours: body.stagger_hours,
                personality: body.personality,
                difficulty: body.difficulty,
                active_from_hour: body.active_from_hour,
                active_hours: body.active_hours,
                actions_per_hour: body.actions_per_hour,
            },
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlanetName {
    id: i32,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ConfigureBody {
    username: Option<String>,
    #[serde(default)]
    planet_names: Vec<PlanetName>,
    personality: Option<String>,
    difficulty: Option<i16>,
    active_from_hour: Option<i16>,
    active_hours: Option<i16>,
    actions_per_hour: Option<i16>,
    capabilities: Option<Value>,
    show_badge: Option<bool>,
}

async fn configure(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(
        &state.database,
        &staff.actor,
        body,
        |body: ConfigureBody| {
            Ok(StaffChange::ConfigureBot {
                user_id,
                change: BotChange {
                    username: body.username,
                    planet_names: body
                        .planet_names
                        .into_iter()
                        .map(|p| (p.id, p.name))
                        .collect(),
                    capabilities: body.capabilities,
                    show_badge: body.show_badge,
                    personality: body.personality,
                    difficulty: body.difficulty,
                    active_from_hour: body.active_from_hour,
                    active_hours: body.active_hours,
                    actions_per_hour: body.actions_per_hour,
                },
            })
        },
    )
    .await
}

/// Without a universe it is for all bots, which has to be said.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScopeBody {
    universe_id: Option<i64>,
    #[serde(default)]
    all: bool,
}

impl ScopeBody {
    fn scope(&self) -> Result<BotScope, StaffError> {
        match (self.universe_id, self.all) {
            (Some(id), false) => Ok(BotScope::Universe(id)),
            (None, true) => Ok(BotScope::All),
            _ => Err(StaffError::Invalid("scope")),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PauseBody {
    universe_id: Option<i64>,
    #[serde(default)]
    all: bool,
    paused: bool,
}

async fn pause_many(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: PauseBody| {
        let scope = ScopeBody {
            universe_id: body.universe_id,
            all: body.all,
        };
        Ok(StaffChange::PauseBots {
            scope: scope.scope()?,
            paused: body.paused,
        })
    })
    .await
}

async fn remove_many(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: ScopeBody| {
        Ok(StaffChange::RemoveBots {
            scope: body.scope()?,
        })
    })
    .await
}

async fn one(state: AppState, staff: Staff, body: Value, change: StaffChange) -> Response {
    run(&state.database, &staff.actor, body, |_: Nothing| Ok(change)).await
}

async fn pause_one(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    let scope = BotScope::One(id);
    let change = StaffChange::PauseBots {
        scope,
        paused: true,
    };
    one(state, staff, body, change).await
}

async fn resume_one(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    let scope = BotScope::One(id);
    let change = StaffChange::PauseBots {
        scope,
        paused: false,
    };
    one(state, staff, body, change).await
}

async fn remove_one(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    let scope = BotScope::One(id);
    one(state, staff, body, StaffChange::RemoveBots { scope }).await
}
