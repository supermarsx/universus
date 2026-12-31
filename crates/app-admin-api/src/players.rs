//! Players: finding them, and changing what they have (ACT-001, ACT-006 to
//! ACT-009, ACT-011).

use std::collections::{BTreeMap, BTreeSet};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_auth::Permission;
use platform_db::{
    GameplayCompletionKind, PlayerFilter, PlayerParts, PlayerSummary, StaffChange, StaffError,
    StaffPlace, StaffPlanetMetadata, StaffScope,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::commands::{change, run, Nothing};
use crate::response::{error, ok, staff_error};
use crate::state::AppState;

const FLEETS: AdminPolicy = AdminPolicy::requires(Permission::FleetManage);
const HOLDINGS: AdminPolicy = AdminPolicy::destructive(Permission::GameResources);

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new(
        "GET",
        "/api/admin/users",
        AdminPolicy::private_read(Permission::UserRead),
    ),
    // Opening a player writes its own audit entry, with the parts shown.
    RoutePolicy::new(
        "GET",
        "/api/admin/users/:id",
        AdminPolicy::requires(Permission::UserRead),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/users/:id/verify-email",
        AdminPolicy::destructive(Permission::UserVerifyEmail),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/users/:id/password-recovery",
        AdminPolicy::destructive(Permission::UserVerifyEmail),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/users/:id/leaderboard",
        AdminPolicy::destructive(Permission::UniverseManage),
    ),
    RoutePolicy::new("POST", "/api/admin/users/:id/resources", HOLDINGS),
    RoutePolicy::new("POST", "/api/admin/users/:id/units", HOLDINGS),
    RoutePolicy::new("POST", "/api/admin/users/:id/research", HOLDINGS),
    RoutePolicy::new("POST", "/api/admin/users/:id/buildings", HOLDINGS),
    RoutePolicy::new("POST", "/api/admin/users/:id/buildings/queue", HOLDINGS),
    RoutePolicy::new("POST", "/api/admin/users/:id/buildings/cancel", HOLDINGS),
    RoutePolicy::new(
        "POST",
        "/api/admin/users/:id/shop-grant",
        AdminPolicy::destructive(Permission::PaymentsRefund),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/users/:id/dark-matter",
        AdminPolicy::destructive(Permission::PaymentsRefund),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/users/:id/view",
        AdminPolicy::destructive(Permission::UserImpersonate),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/views/:id/end",
        AdminPolicy::requires(Permission::UserImpersonate),
    ),
    RoutePolicy::new("POST", "/api/admin/planets/:id/edit", HOLDINGS),
    RoutePolicy::new(
        "POST",
        "/api/admin/planets/:id/move",
        AdminPolicy::destructive(Permission::UserWrite),
    ),
    RoutePolicy::new("GET", "/api/admin/fleets/stuck", FLEETS),
    RoutePolicy::new("POST", "/api/admin/fleets/:id/recall", FLEETS),
    RoutePolicy::new("POST", "/api/admin/fleets/:id/retry", FLEETS),
    RoutePolicy::new(
        "POST",
        "/api/admin/fleets/:id/send-home",
        AdminPolicy::destructive(Permission::FleetManage),
    ),
    RoutePolicy::new(
        "GET",
        "/api/admin/orders/failed",
        AdminPolicy::requires(Permission::GameResources),
    ),
    RoutePolicy::new("POST", "/api/admin/orders/:kind/:id/refund", HOLDINGS),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/users", get(search))
        .route("/api/admin/users/:id", get(detail))
        .route(
            "/api/admin/users/:id/password-recovery",
            post(password_recovery),
        )
        .route("/api/admin/users/:id/verify-email", post(verify_email))
        .route("/api/admin/users/:id/leaderboard", post(leaderboard))
        .route("/api/admin/users/:id/resources", post(resources))
        .route("/api/admin/users/:id/units", post(units))
        .route("/api/admin/users/:id/research", post(research))
        .route("/api/admin/users/:id/buildings", post(buildings))
        .route("/api/admin/users/:id/buildings/queue", post(queue_building))
        .route(
            "/api/admin/users/:id/buildings/cancel",
            post(cancel_building),
        )
        .route("/api/admin/users/:id/shop-grant", post(shop_grant))
        .route("/api/admin/users/:id/dark-matter", post(dark_matter))
        .route("/api/admin/users/:id/view", post(start_view))
        .route("/api/admin/views/:id/end", post(end_view))
        .route("/api/admin/planets/:id/edit", post(edit_planet))
        .route("/api/admin/planets/:id/move", post(move_planet))
        .route("/api/admin/fleets/stuck", get(stuck_fleets))
        .route("/api/admin/fleets/:id/recall", post(recall_fleet))
        .route("/api/admin/fleets/:id/retry", post(retry_fleet))
        .route("/api/admin/fleets/:id/send-home", post(send_fleet_home))
        .route("/api/admin/orders/failed", get(failed_orders))
        .route("/api/admin/orders/:kind/:id/refund", post(refund_order))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SearchQuery {
    universe_id: Option<i64>,
    event_mentions: Option<String>,
    event_prefix: Option<String>,
    count: Option<bool>,
    search: Option<String>,
    email: Option<String>,
    banned: Option<bool>,
    bot: Option<bool>,
    inactivity: Option<String>,
    sort: Option<String>,
    direction: Option<String>,
    after_id: Option<i32>,
    limit: Option<i64>,
}

async fn view_targets(
    state: &AppState,
    staff: &Staff,
    players: &[PlayerSummary],
) -> Result<BTreeSet<i32>, StaffError> {
    let candidates: Vec<_> = players
        .iter()
        .filter(|player| {
            player.id != staff.access.user_id
                && staff
                    .access
                    .allows_in(Permission::UserImpersonate, player.universe_id)
        })
        .map(|player| player.id)
        .collect();
    state
        .database
        .staff_view_targets(&staff.actor, &candidates)
        .await
}

fn summary_json(player: &PlayerSummary, eligible: &BTreeSet<i32>, personal: bool) -> Value {
    json!({
        "id": player.id,
        "username": player.username,
        "universeId": player.universe_id,
        "canViewGame": eligible.contains(&player.id),
        "allianceTag": player.alliance_tag,
        "totalScore": player.total_score,
        "leaderboardRank": player.leaderboard_rank,
        "leaderboardHidden": player.leaderboard_hidden,
        "banned": player.is_banned,
        "isBot": player.is_bot,
        "onVacation": player.on_vacation,
        "inactivity": player.inactivity.as_deref().filter(|_| personal),
        "warnings": player.warnings,
        "registeredAtUnix": player.registered_at_unix,
        "online": personal.then_some(player.online),
        "lastSeenAtUnix": player.last_seen_at_unix.filter(|_| personal),
        "sortKey": player.sort_key,
    })
}

async fn search(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<SearchQuery>,
) -> Response {
    if query.event_mentions.is_some() || query.event_prefix.is_some() {
        let Some(world) = query.universe_id.filter(|id| *id > 0) else {
            return error(StatusCode::BAD_REQUEST, "input");
        };
        if !staff.access.allows_in(Permission::UserRead, world) {
            return error(StatusCode::FORBIDDEN, "permission_denied");
        }
        if let Err(refused) = crate::achievements::check_event_scope(&staff, world) {
            return staff_error(refused);
        }
        if query.count.is_some()
            || query.search.is_some()
            || query.email.is_some()
            || query.banned.is_some()
            || query.bot.is_some()
            || query.inactivity.is_some()
            || query.sort.is_some()
            || query.direction.is_some()
            || query.after_id.is_some()
            || query.limit.is_some()
        {
            return error(StatusCode::BAD_REQUEST, "input");
        }
        return match state
            .database
            .event_recipients(
                world,
                query.event_mentions.as_deref(),
                query.event_prefix.as_deref(),
            )
            .await
        {
            Ok(players) => ok(json!({"players":players})),
            Err(refused) => staff_error(refused),
        };
    }
    // An address may be searched only where addresses may be seen: otherwise the
    // hit itself would tell whose it is.
    if !matches!(
        query.inactivity.as_deref(),
        None | Some("warning" | "inactive" | "long")
    ) {
        return error(StatusCode::BAD_REQUEST, "input");
    }
    let descending = match query.direction.as_deref().unwrap_or("asc") {
        "asc" => false,
        "desc" => true,
        _ => return error(StatusCode::BAD_REQUEST, "input"),
    };
    let permission = if query.email.is_some()
        || query.inactivity.is_some()
        || query.sort.as_deref() == Some("inactivity")
    {
        Permission::UserPersonal
    } else {
        Permission::UserRead
    };
    let Some(scope) = staff.access.scope(permission) else {
        return error(StatusCode::FORBIDDEN, "permission_denied");
    };
    // Routing selects a shard, not a permission or a universe within it.
    // Narrow the authorized scope for the rows, totals and the cursor alike.
    let scope = match query.universe_id {
        None => scope,
        Some(id) if id <= 0 => return error(StatusCode::BAD_REQUEST, "input"),
        Some(id) if staff.access.allows_in(permission, id) => StaffScope::Universes(vec![id]),
        Some(_) => return error(StatusCode::FORBIDDEN, "permission_denied"),
    };
    let filter = PlayerFilter {
        search: query.search,
        email: query.email,
        banned: query.banned,
        bot: query.bot,
        inactivity: query.inactivity,
        sort: query.sort,
        descending,
        after_id: query.after_id,
        limit: query.limit.unwrap_or(50),
    };
    match state
        .database
        .search_players_page(&scope, &filter, query.count.unwrap_or(false))
        .await
    {
        Ok((players, total)) => match view_targets(&state, &staff, &players).await {
            Ok(eligible) => {
                let mut answer = json!({"players": players.iter().map(|player| summary_json(player, &eligible, staff.access.allows_in(Permission::UserPersonal, player.universe_id))).collect::<Vec<_>>()});
                if let Some(total) = total {
                    answer["total"] = json!(total);
                }
                ok(answer)
            }
            Err(refused) => staff_error(refused),
        },
        Err(refused) => staff_error(refused),
    }
}

async fn detail(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i32>,
) -> Response {
    let Some(scope) = staff.access.scope(Permission::UserRead) else {
        return error(StatusCode::FORBIDDEN, "permission_denied");
    };
    // The parts depend on the universe of the player.
    let universe_id = match state.database.player_universe(id).await {
        Ok(universe_id) => universe_id,
        Err(refused) => return staff_error(refused),
    };
    let parts = PlayerParts {
        personal: staff
            .access
            .allows_in(Permission::UserPersonal, universe_id),
        ledger: staff
            .access
            .allows_in(Permission::PaymentsRead, universe_id),
    };
    let opened = state
        .database
        .open_player(&staff.actor, &staff.access.roles, &scope, id, parts)
        .await;
    match opened {
        Ok(player) => {
            let mut answer =
                match view_targets(&state, &staff, std::slice::from_ref(&player.summary)).await {
                    Ok(eligible) => summary_json(&player.summary, &eligible, parts.personal),
                    Err(refused) => return staff_error(refused),
                };
            let is_self = staff.actor.user_id() == Some(id);
            let can_self = is_self
                && match staff.actor.can_edit_own_player(&state.database).await {
                    Ok(allowed) => allowed,
                    Err(error) => return staff_error(error),
                };
            for (name, value) in [
                ("canSelfGrant", json!(can_self)),
                (
                    "canManageLeaderboard",
                    json!(
                        (!is_self || can_self)
                            && staff
                                .access
                                .allows_in(Permission::UniverseManage, universe_id)
                    ),
                ),
                ("darkMatter", json!(player.dark_matter)),
                ("fleetsInFlight", json!(player.fleets_in_flight)),
                ("roles", json!(player.roles)),
                ("badges", player.shown_badges),
                ("planets", json!(player.planets)),
                ("moons", json!(player.moons)),
                ("research", player.research),
                (
                    "researchOptions",
                    json!(platform_db::research_columns()
                        .into_iter()
                        .map(|(_, column)| column)
                        .collect::<Vec<_>>()),
                ),
                ("orders", json!(player.orders)),
                ("fleets", json!(player.fleets)),
                ("cases", json!(player.cases)),
                ("bans", json!(player.bans)),
                ("warningList", json!(player.warnings)),
                ("mutes", json!(player.mutes)),
                (
                    "canVerifyEmail",
                    json!(
                            staff.access.roles.iter().any(|role| role == "superadmin")
                                && staff.access.user_id != id
                                && player.personal.as_ref().is_some_and(|p| p["emailVerified"]
                                    == false
                                    && p["isBot"] == false)
                        ),
                ),
                (
                    "canManagePassword",
                    json!(
                        staff.actor.local_superadmin(&staff.access.roles)
                            && staff.access.user_id != id
                            && player
                                .personal
                                .as_ref()
                                .is_some_and(|p| p["emailVerified"] == true
                                    && p["isBot"] == false
                                    && p["primaryAccount"] == true)
                    ),
                ),
                ("personal", json!(player.personal)),
                ("darkMatterLedger", json!(player.ledger)),
            ] {
                answer[name] = value;
            }
            ok(answer)
        }
        Err(refused) => staff_error(refused),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VerifyEmail {
    expected_email: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PasswordRecovery {
    expected_email: String,
    mode: String,
}

async fn password_recovery(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    if !staff.actor.local_superadmin(&staff.access.roles) {
        return staff_error(StaffError::PermissionDenied);
    }
    let Some(key) = state.evidence_key.as_ref() else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "deliveries_not_configured");
    };
    run(
        &state.database,
        &staff.actor,
        body,
        |input: PasswordRecovery| {
            let require = match input.mode.as_str() {
                "send" => None,
                "require" => Some(true),
                "clear" => Some(false),
                _ => return Err(StaffError::Invalid("mode")),
            };
            Ok(StaffChange::PasswordRecovery {
                user_id,
                address: platform_db::EmailConfirmation::new(&input.expected_email, key),
                require,
            })
        },
    )
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LeaderboardVisibility {
    hidden: bool,
}

async fn leaderboard(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    let universe_id = match state.database.player_universe(user_id).await {
        Ok(id) => id,
        Err(error) => return staff_error(error),
    };
    run(
        &state.database,
        &staff.actor,
        body,
        |input: LeaderboardVisibility| {
            Ok(StaffChange::LeaderboardVisibility {
                user_id,
                universe_id,
                hidden: input.hidden,
            })
        },
    )
    .await
}

async fn verify_email(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    let Some(key) = state.evidence_key.as_ref() else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "deliveries_not_configured");
    };
    run(&state.database, &staff.actor, body, |input: VerifyEmail| {
        Ok(StaffChange::VerifyEmail {
            user_id,
            address: platform_db::EmailConfirmation::new(&input.expected_email, key),
        })
    })
    .await
}

/// Where a change takes effect: exactly one of both.
fn place(planet_id: Option<i32>, moon_id: Option<i32>) -> Result<StaffPlace, StaffError> {
    match (planet_id, moon_id) {
        (Some(id), None) => Ok(StaffPlace::Planet(id)),
        (None, Some(id)) => Ok(StaffPlace::Moon(id)),
        _ => Err(StaffError::Invalid("planet_or_moon")),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResourcesBody {
    planet_id: Option<i32>,
    moon_id: Option<i32>,
    #[serde(default)]
    metal: i64,
    #[serde(default)]
    crystal: i64,
    #[serde(default)]
    deuterium: i64,
}

async fn resources(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(
        &state.database,
        &staff.actor,
        body,
        |body: ResourcesBody| {
            Ok(StaffChange::AdjustResources {
                user_id,
                place: place(body.planet_id, body.moon_id)?,
                metal: body.metal,
                crystal: body.crystal,
                deuterium: body.deuterium,
            })
        },
    )
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UnitsBody {
    planet_id: Option<i32>,
    moon_id: Option<i32>,
    units: BTreeMap<String, i64>,
}

async fn units(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: UnitsBody| {
        Ok(StaffChange::AdjustUnits {
            user_id,
            place: place(body.planet_id, body.moon_id)?,
            units: body.units,
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResearchBody {
    technology: String,
    expected_level: i32,
    level: i32,
}

async fn research(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: ResearchBody| {
        Ok(StaffChange::SetResearch {
            user_id,
            technology: body.technology,
            expected_level: body.expected_level,
            level: body.level,
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BuildingBody {
    planet_id: Option<i32>,
    moon_id: Option<i32>,
    building: String,
    level: i32,
}

async fn buildings(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: BuildingBody| {
        Ok(StaffChange::SetBuilding {
            user_id,
            place: place(body.planet_id, body.moon_id)?,
            building: body.building,
            level: body.level,
        })
    })
    .await
}

async fn queue_building(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: BuildingBody| {
        Ok(StaffChange::QueueBuilding {
            user_id,
            place: place(body.planet_id, body.moon_id)?,
            building: body.building,
            level: body.level,
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CancelBuildingBody {
    planet_id: Option<i32>,
    moon_id: Option<i32>,
    order_id: i32,
}

async fn cancel_building(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(
        &state.database,
        &staff.actor,
        body,
        |body: CancelBuildingBody| {
            Ok(StaffChange::CancelBuilding {
                user_id,
                place: place(body.planet_id, body.moon_id)?,
                order_id: body.order_id,
            })
        },
    )
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DarkMatterBody {
    amount: i32,
}

async fn dark_matter(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(
        &state.database,
        &staff.actor,
        body,
        |body: DarkMatterBody| {
            Ok(StaffChange::AdjustDarkMatter {
                user_id,
                amount: body.amount,
            })
        },
    )
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ShopGrantBody {
    code: String,
    cosmetic: bool,
    planet_id: Option<i32>,
    expected_price: i32,
}

async fn shop_grant(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(
        &state.database,
        &staff.actor,
        body,
        |body: ShopGrantBody| {
            Ok(StaffChange::ShopGrant {
                user_id,
                code: body.code,
                cosmetic: body.cosmetic,
                planet_id: body.planet_id,
                expected_price: body.expected_price,
            })
        },
    )
    .await
}

/// Answers with a code. The page opens the game with it, and the gateway takes
/// it once. A repeated request gets a new code while the first is unused.
async fn start_view(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    let started = async {
        let mut view = change(&state.database, &staff.actor, body, |_: Nothing| {
            Ok(StaffChange::StartView { user_id })
        })
        .await?;
        let view_id = view["viewId"].as_i64().unwrap_or_default();
        view["code"] = state
            .database
            .issue_staff_view_code(&staff.actor, view_id)
            .await?
            .into();
        Ok(view)
    };
    match started.await {
        Ok(view) => ok(view),
        Err(refused) => staff_error(refused),
    }
}

async fn end_view(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(view_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |_: Nothing| {
        Ok(StaffChange::EndView { view_id })
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveBody {
    galaxy: i32,
    system: i32,
    position: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EditPlanetBody {
    user_id: i32,
    expected: StaffPlanetMetadata,
    metadata: StaffPlanetMetadata,
}

async fn edit_planet(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(planet_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(
        &state.database,
        &staff.actor,
        body,
        |body: EditPlanetBody| {
            Ok(StaffChange::SetPlanet {
                user_id: body.user_id,
                planet_id,
                expected: body.expected,
                metadata: body.metadata,
            })
        },
    )
    .await
}

async fn move_planet(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(planet_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: MoveBody| {
        Ok(StaffChange::MovePlanet {
            planet_id,
            galaxy: body.galaxy,
            system: body.system,
            position: body.position,
        })
    })
    .await
}

fn database_error(cause: String) -> Response {
    staff_error(StaffError::Database(cause))
}

async fn stuck_fleets(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
) -> Response {
    let delayed = match state.database.delayed_fleets(None).await {
        Ok(delayed) => delayed,
        Err(cause) => return database_error(cause),
    };
    let delayed = delayed
        .iter()
        .filter(|fleet| {
            staff
                .access
                .allows_in(Permission::FleetManage, fleet.universe_id)
        })
        .map(|fleet| {
            json!({
                "fleetId": fleet.fleet_id,
                "universeId": fleet.universe_id,
                "userId": fleet.user_id,
                "missionType": fleet.mission_type,
                "status": fleet.status,
                "failedAttempts": fleet.failed_attempts,
                "dueAtUnix": fleet.due_at_unix,
                "nextAttemptAtUnix": fleet.next_attempt_at_unix,
                "failure": fleet.reason,
            })
        })
        .collect::<Vec<_>>();
    match state.database.stuck_fleets(None).await {
        Ok(fleets) => ok(json!({"delayed": delayed, "fleets": fleets
            .iter()
            .filter(|fleet| {
                staff.access.allows_in(Permission::FleetManage, fleet.universe_id)
            })
            .map(|fleet| json!({
                "fleetId": fleet.fleet_id,
                "universeId": fleet.universe_id,
                "userId": fleet.user_id,
                "missionType": fleet.mission_type,
                "status": fleet.status,
                "failedAttempts": fleet.failed_attempts,
                "dueAtUnix": fleet.due_at_unix,
                "nextAttemptAtUnix": fleet.next_attempt_at_unix,
                "cargo": {
                    "metal": fleet.cargo_metal,
                    "crystal": fleet.cargo_crystal,
                    "deuterium": fleet.cargo_deuterium,
                },
                "ships": fleet.ships,
                "marketListingId": fleet.market_listing_id,
                "treasuryAllianceId": fleet.treasury_alliance_id,
                "treasuryReserve": fleet.treasury_reserve,
            }))
            .collect::<Vec<_>>()})),
        Err(cause) => database_error(cause),
    }
}

async fn fleet_change(state: &AppState, staff: &Staff, body: Value, make: StaffChange) -> Response {
    run(&state.database, &staff.actor, body, |_: Nothing| Ok(make)).await
}

async fn recall_fleet(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(fleet_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    fleet_change(&state, &staff, body, StaffChange::RecallFleet { fleet_id }).await
}

async fn retry_fleet(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(fleet_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    fleet_change(&state, &staff, body, StaffChange::RetryFleet { fleet_id }).await
}

async fn send_fleet_home(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(fleet_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    fleet_change(
        &state,
        &staff,
        body,
        StaffChange::SendFleetHome { fleet_id },
    )
    .await
}

const ORDER_KINDS: [(&str, GameplayCompletionKind); 3] = [
    ("building", GameplayCompletionKind::Building),
    ("research", GameplayCompletionKind::Research),
    ("shipyard", GameplayCompletionKind::Shipyard),
];

async fn failed_orders(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
) -> Response {
    let universes = match staff.access.scope(Permission::GameResources) {
        None => return error(StatusCode::FORBIDDEN, "permission_denied"),
        Some(StaffScope::Everywhere) => None,
        Some(StaffScope::Universes(universes)) => Some(universes),
    };
    let kind_name = |wanted: GameplayCompletionKind| {
        ORDER_KINDS
            .iter()
            .find(|(_, kind)| *kind == wanted)
            .map(|(name, _)| name)
    };
    let delayed = match state
        .database
        .delayed_orders_of(universes.as_deref(), 200)
        .await
    {
        Ok(delayed) => delayed,
        Err(cause) => return database_error(cause),
    };
    let delayed = delayed
        .iter()
        .map(|order| {
            json!({
                "kind": kind_name(order.kind),
                "orderId": order.id,
                "userId": order.user_id,
                "planetId": order.planet_id,
                "moonId": order.moon_id,
                "item": order.item_type,
                "isDemolition": order.is_demolition,
                "attempts": order.attempts,
                "nextAttemptAtUnix": order.next_attempt_at_unix,
                "failure": order.reason,
            })
        })
        .collect::<Vec<_>>();
    match state
        .database
        .failed_orders_of(universes.as_deref(), 200)
        .await
    {
        Ok(orders) => ok(json!({"delayed": delayed, "orders": orders
            .iter()
            .map(|order| json!({
                "kind": kind_name(order.kind),
                "orderId": order.id,
                "userId": order.user_id,
                "planetId": order.planet_id,
                "moonId": order.moon_id,
                "item": order.item_type,
                "isDemolition": order.is_demolition,
                "targetLevel": order.target_level,
                "quantity": order.quantity,
                "delivered": order.delivered,
                "failure": order.reason,
                "owed": {
                    "metal": order.metal,
                    "crystal": order.crystal,
                    "deuterium": order.deuterium,
                },
                "refunded": order.refunded,
            }))
            .collect::<Vec<_>>()})),
        Err(cause) => database_error(cause),
    }
}

async fn refund_order(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path((kind, order_id)): Path<(String, i32)>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |_: Nothing| {
        let (_, kind) = ORDER_KINDS
            .into_iter()
            .find(|(name, _)| *name == kind)
            .ok_or(StaffError::Invalid("order_kind"))?;
        Ok(StaffChange::RefundOrder { kind, order_id })
    })
    .await
}
