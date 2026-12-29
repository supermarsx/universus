//! Universe list for everyone, and settings, life cycle and merges for staff.

use axum::extract::rejection::JsonRejection;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Extension, Json, Router};
use game_galaxy::Coordinates;
use game_universe::{LocalizedText, UniverseState};
use platform_auth::LiveSession;
use platform_db::{
    Database, MergeAnnouncement, UniverseActor, UniverseChange, UniverseCreateInput,
    UniverseLanding, UniverseLandingInput, UniverseMergeError, UniverseMergePhase,
    UniverseMergePlan, UniverseMergeProgress, UniversePlayAccess, UniverseRow, UniverseWriteError,
    DEFAULT_LANDING_HOURS, MAX_LANDING_HOURS, MIN_LANDING_HOURS,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::accounts::AccountRepository;
use crate::auth_guard::{require_recent_proof, AuthUser};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{
    bad_request, conflict, not_found, service_unavailable, success, unauthorized, Rejection,
};

mod feed;

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/universe-feed", ActorPolicy::Player),
    rule!("GET", "/api/universe-feed/unread", ActorPolicy::Player),
    rule!("POST", "/api/universe-feed/read", ActorPolicy::Player),
    rule!("GET", "/api/season-pass", ActorPolicy::Player),
    rule!("POST", "/api/season-pass", ActorPolicy::Player),
    rule!("GET", "/api/universe", ActorPolicy::Public),
    rule!("GET", "/api/universe/:id", ActorPolicy::Public),
    rule!("POST", "/api/universe/create", ActorPolicy::Admin),
    rule!("POST", "/api/universe/:id/seed", ActorPolicy::Admin),
    rule!("GET", "/api/universe/:id/stats", ActorPolicy::Admin),
    rule!(
        "POST",
        "/api/universe/:id/maintenance/start",
        ActorPolicy::Admin
    ),
    rule!(
        "POST",
        "/api/universe/:id/maintenance/stop",
        ActorPolicy::Admin
    ),
    rule!(
        "PATCH",
        "/api/universe/:id/registration",
        ActorPolicy::Admin
    ),
    rule!("PATCH", "/api/universe/:id/speed", ActorPolicy::Admin),
    rule!(
        "PATCH",
        "/api/universe/:id/announcement",
        ActorPolicy::Admin
    ),
    rule!(
        "PATCH",
        "/api/universe/:id/lifecycle",
        ActorPolicy::SuperAdmin
    ),
    rule!("GET", "/api/universe/:id/merge", ActorPolicy::SuperAdmin),
    rule!("PATCH", "/api/universe/:id/merge", ActorPolicy::SuperAdmin),
    rule!("DELETE", "/api/universe/:id/merge", ActorPolicy::SuperAdmin),
    rule!(
        "POST",
        "/api/universe/:id/merge/announcement",
        ActorPolicy::SuperAdmin
    ),
];

pub fn router() -> Router {
    Router::new()
        .route(
            "/api/season-pass",
            get(pass_info)
                .post(purchase_pass)
                .route_layer(axum::middleware::from_fn(super::shop::purchase_session)),
        )
        .route("/api/universe-feed", get(feed::list))
        .route("/api/universe-feed/unread", get(feed::unread))
        .route("/api/universe-feed/read", post(feed::read))
        .route("/api/universe", get(list_universes_handler))
        .route("/api/universe/create", post(create_handler))
        .route("/api/universe/:id", get(detail_handler))
        .route("/api/universe/:id/seed", post(seed_handler))
        .route("/api/universe/:id/stats", get(stats_handler))
        .route(
            "/api/universe/:id/maintenance/start",
            post(maintenance_start_handler),
        )
        .route(
            "/api/universe/:id/maintenance/stop",
            post(maintenance_stop_handler),
        )
        .route(
            "/api/universe/:id/registration",
            patch(registration_handler),
        )
        .route("/api/universe/:id/lifecycle", patch(lifecycle_handler))
        .route("/api/universe/:id/speed", patch(speed_handler))
        .route("/api/universe/:id/merge", get(merge_progress_handler))
        .route("/api/universe/:id/merge", patch(merge_handler))
        .route("/api/universe/:id/merge", delete(merge_cancel_handler))
        .route(
            "/api/universe/:id/merge/announcement",
            post(merge_announcement_handler),
        )
        .route(
            "/api/universe/:id/announcement",
            patch(announcement_handler),
        )
}

// ---------------------------------------------------------------------------
// Maintenance check for the gateway middleware
// ---------------------------------------------------------------------------

/// What works in every state of a universe: signing in and out, privacy
/// requests, the list that shows the state, unsubscribing, taking an app its
/// access away and the reports of providers. Payments wait: what was paid
/// arrives by the report of the provider.
const ALWAYS_OPEN: &[&str] = &[
    "/api/auth/",
    "/api/funding",
    "/api/communications/unsubscribe",
    "/api/mcp/tokens",
    "/api/privacy/",
    "/api/universe",
    "/api/webhooks/",
];

/// Refuses a player while the universe of the session is not online (UNI-006).
/// Staff retain maintenance access, but scheduled play hours apply to all gameplay. `database` is the one that holds this universe. The map routes
/// call it themselves; the gateway middleware does it for all others.
pub(crate) async fn check_universe_is_playable(
    database: &Database,
    role: &str,
    universe_id: Option<i64>,
    path: &str,
) -> Result<(), Rejection> {
    let Some(universe_id) = universe_id else {
        return Ok(());
    };
    if ALWAYS_OPEN.iter().any(|prefix| path.starts_with(prefix)) || path.starts_with("/api/admin/")
    {
        return Ok(());
    }
    match database.universe_play_access(universe_id).await {
        Ok(UniversePlayAccess::Open) => Ok(()),
        Ok(access @ UniversePlayAccess::OutsideHours { .. }) => Err(not_playable(access).into()),
        Ok(_) if role != "player" => Ok(()),
        Ok(access) => Err(not_playable(access).into()),
        Err(error) => Err(fault(error).into()),
    }
}

/// The answer to a player in a universe that is not online. Requests that were
/// let in just before it left play get the same.
pub(super) fn not_playable(access: UniversePlayAccess) -> Response {
    let (status, code, error, notice) = match access {
        // An open universe has left this state again: the next try can work.
        UniversePlayAccess::Open => (
            StatusCode::SERVICE_UNAVAILABLE,
            "universe_maintenance",
            "The universe was in maintenance",
            None,
        ),
        UniversePlayAccess::Maintenance { notice } => (
            StatusCode::SERVICE_UNAVAILABLE,
            "universe_maintenance",
            "The universe is in maintenance",
            notice,
        ),
        UniversePlayAccess::OutsideHours { next_open_at } => {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "success": false, "code": "universe_outside_hours",
                    "error": "This universe is outside its scheduled play hours.",
                    "nextOpenAt": next_open_at
                })),
            )
                .into_response()
        }
        UniversePlayAccess::NotOpenYet => (
            StatusCode::FORBIDDEN,
            "universe_not_open",
            "The universe is not open yet",
            None,
        ),
        UniversePlayAccess::Closed | UniversePlayAccess::Unknown => (
            StatusCode::FORBIDDEN,
            "universe_closed",
            "The universe is closed",
            None,
        ),
    };
    let body = json!({"success": false, "code": code, "error": error, "notice": notice});
    (status, Json(body)).into_response()
}

// ---------------------------------------------------------------------------
// Answers
// ---------------------------------------------------------------------------

/// What everyone may read (UNI-012).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct UniverseSummary {
    rules: Value,
    fleet_factor: f64,
    paid_boosts: String,
    season: Option<Value>,
    id: i64,
    name: String,
    speed: i32,
    state: &'static str,
    player_count: i64,
    description: String,
    /// Whether a new account can join now.
    signup_announcement: String,
    approval_required: bool,
    registration_open: bool,
    created_at: i64,
    launch_at: Option<i64>,
    launch_pending: bool,
    #[serde(skip_serializing_if = "Value::is_null")]
    play_hours: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_open_at: Option<i64>,
    preregistration_open: bool,
    invitation_only: bool,
    show_selector_when_single: bool,
    announcement: Option<Value>,
    maintenance_notice: Option<Value>,
    /// Set while a merge is announced: nothing new starts.
    merge: Option<Value>,
}

/// Why nothing starts, and until when at the latest.
fn announcement_view(merge: &MergeAnnouncement) -> Value {
    json!({"until": merge.until_unix, "notice": merge.notice})
}

/// The answer to a launch, trade or missile while a merge is announced.
pub(super) fn merging_refusal(merge: &MergeAnnouncement, message: &str) -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({
            "success": false, "code": "universe_merging", "error": message,
            "until": merge.until_unix, "notice": merge.notice,
        })),
    )
        .into_response()
}

impl From<UniverseRow> for UniverseSummary {
    fn from(row: UniverseRow) -> Self {
        Self {
            registration_open: row.accepts_registrations(),
            rules: row.public_rules.clone(),
            fleet_factor: f64::from(row.fleet_speed_multiplier_milli) / 1_000.0,
            paid_boosts: row.paid_boosts.clone(),
            season: row.season.clone(),
            description: row.description.clone(),
            signup_announcement: row.signup_announcement.clone(),
            approval_required: row.approval_required,
            created_at: row.created_at,
            launch_at: row.launch_at,
            launch_pending: row.launch_pending,
            play_hours: row.play_hours.clone(),
            next_open_at: row.next_open_at,
            preregistration_open: row.preregistration_open,
            invitation_only: row.invitation_only,
            show_selector_when_single: row.show_selector_when_single,
            merge: row.announced_merge().as_ref().map(announcement_view),
            id: row.id,
            name: row.name,
            speed: row.speed,
            state: row.state.as_str(),
            player_count: row.player_count,
            announcement: row.announcement,
            maintenance_notice: row.maintenance_notice,
        }
    }
}

/// With the settings that only staff see.
fn staff_view(row: UniverseRow) -> Value {
    json!({
        "registrationSwitch": row.registration_open,
        "seed": row.seed,
        "fleetSpeedMultiplier": f64::from(row.fleet_speed_multiplier_milli) / 1_000.0,
        "maintenanceStartedAtUnix": row.maintenance_started_at_unix,
        "mergedInto": row.merged_into,
        "universe": UniverseSummary::from(row),
    })
}

fn plan_view(plan: &UniverseMergePlan) -> Value {
    let at = |at: Coordinates| json!({"galaxy": at.galaxy, "system": at.system, "position": at.position});
    json!({
        "planId": plan.digest,
        "source": {"id": plan.source.id, "name": plan.source.name},
        "target": {"id": plan.target.id, "name": plan.target.name},
        "canRun": plan.blockers.is_empty(),
        "blockers": plan.blockers.iter().map(|blocker| json!({
            "code": blocker.code, "message": blocker.message, "count": blocker.count,
        })).collect::<Vec<_>>(),
        "moving": {
            "players": plan.players_moving, "planets": plan.planets_moving,
            "moons": plan.moons_moving, "rows": plan.rows,
        },
        "relocatedPlanets": plan.relocations.iter().map(|planet| json!({
            "planetId": planet.planet_id, "name": planet.planet_name,
            "ownerId": planet.owner_id, "owner": planet.owner_name,
            "from": at(planet.from), "to": at(planet.to),
        })).collect::<Vec<_>>(),
        "renamedAlliances": plan.alliance_changes.iter().map(|change| json!({
            "allianceId": change.alliance_id,
            "oldName": change.old_name, "newName": change.new_name,
            "oldTag": change.old_tag, "newTag": change.new_tag,
        })).collect::<Vec<_>>(),
        "collidingPlayerNames": plan.player_name_collisions,
        "combinedDebris": plan.debris_merges.iter().map(|field| json!({
            "at": at(field.at), "addedMetal": field.metal,
            "addedCrystal": field.crystal, "addedDeuterium": field.deuterium,
        })).collect::<Vec<_>>(),
        "sessionsEnding": plan.sessions_ending,
        "speed": {"from": plan.source.speed, "to": plan.target.speed},
        "fleetSpeedMultiplier": {
            "from": f64::from(plan.source.fleet_speed_multiplier_milli) / 1_000.0,
            "to": f64::from(plan.target.fleet_speed_multiplier_milli) / 1_000.0,
        },
        "sourceAfterwards": "closed",
    })
}

fn unavailable() -> Response {
    service_unavailable("Universe data is unavailable")
}

fn fault(error: String) -> Response {
    tracing::error!(%error, "universe query failed");
    unavailable()
}

fn write_error(error: UniverseWriteError) -> Response {
    match error {
        UniverseWriteError::NotFound => not_found("Universe not found"),
        UniverseWriteError::Invalid(message) => bad_request(&message),
        UniverseWriteError::Conflict(message) => conflict(&message),
        UniverseWriteError::Busy => service_unavailable("The universe is busy, try again"),
        UniverseWriteError::Database(error) => fault(error),
    }
}

fn answer(result: Result<Response, Rejection>) -> Response {
    result.unwrap_or_else(IntoResponse::into_response)
}

fn body<T: DeserializeOwned>(payload: Result<Json<T>, JsonRejection>) -> Result<T, Rejection> {
    payload
        .map(|Json(value)| value)
        .map_err(|error| bad_request(&error.to_string()).into())
}

fn actor(user: &platform_auth::AuthUser) -> Result<UniverseActor, Rejection> {
    Ok(UniverseActor {
        user_id: user
            .user_id
            .parse()
            .map_err(|_| unauthorized("The session names no account"))?,
        universe_id: user.universe_id,
    })
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PassRequest {
    ladder_id: i32,
    price: i32,
}

async fn pass_info(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
) -> Result<Response, Rejection> {
    let db = db.ok_or_else(|| service_unavailable("Universe unavailable"))?;
    Ok(success(
        db.player_season(super::shop::player(&user)?)
            .await
            .map_err(fault)?,
    ))
}

async fn purchase_pass(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Json(request): Json<PassRequest>,
) -> Result<Response, Rejection> {
    let db = db.ok_or_else(|| service_unavailable("Universe unavailable"))?;
    let balance = db
        .buy_season_pass(
            super::shop::player(&user)?,
            request.ladder_id,
            request.price,
        )
        .await
        .map_err(super::shop::failed)?;
    Ok(success(json!({"balance":balance})))
}

async fn list_universes_handler(Extension(database): Extension<Option<Database>>) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    match database.list_universes().await {
        Ok(rows) => success(
            rows.into_iter()
                .map(UniverseSummary::from)
                .collect::<Vec<_>>(),
        ),
        Err(error) => fault(error),
    }
}

async fn detail_handler(
    Extension(database): Extension<Option<Database>>,
    Path(id): Path<i64>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    match database.get_universe(id).await {
        Ok(Some(row)) => success(UniverseSummary::from(row)),
        Ok(None) => not_found("Universe not found"),
        Err(error) => fault(error),
    }
}

async fn stats_handler(
    Extension(database): Extension<Option<Database>>,
    Path(id): Path<i64>,
) -> Response {
    answer(
        async {
            let database = database.ok_or_else(unavailable)?;
            let row = database
                .get_universe(id)
                .await
                .map_err(fault)?
                .ok_or_else(|| not_found("Universe not found"))?;
            let stats = database.universe_stats(id).await.map_err(fault)?;
            let mut view = staff_view(row);
            view["universeId"] = json!(stats.universe_id);
            view["players"] = json!(stats.players);
            view["activePlayers"] = json!(stats.active_players);
            view["occupiedPlanets"] = json!(stats.occupied_planets);
            view["fleetsInFlight"] = json!(stats.fleets_in_flight);
            view["activeWars"] = json!(stats.active_wars);
            Ok(success(view))
        }
        .await,
    )
}

// ---------------------------------------------------------------------------
// Changing
// ---------------------------------------------------------------------------

fn default_speed() -> i64 {
    1
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateRequest {
    name: String,
    #[serde(default = "default_speed")]
    speed: i64,
    #[serde(default = "default_true")]
    registration_open: bool,
    seed: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedRequest {
    seed: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RegistrationRequest {
    open: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SpeedRequest {
    speed: Option<i64>,
    /// 0.1 to 100, on top of the general fleet speed.
    fleet_speed_multiplier: Option<f64>,
}

/// Text per language. `en-US` is required, and shown where one is missing.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct NoticeRequest {
    #[serde(default)]
    text: LocalizedText,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LifecycleRequest {
    state: String,
    #[serde(default)]
    text: LocalizedText,
}

/// Without `dryRun: false` nothing is changed. A real merge names the plan that
/// the dry run returned. It is only started: the scheduler does the work, and
/// `GET` on the same path tells how far it is.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MergeRequest {
    target_universe_id: i64,
    #[serde(default = "default_true")]
    dry_run: bool,
    plan_id: Option<String>,
}

/// Without `dryRun: false` nothing is changed. The answer tells what is under way
/// and what the merge would do as things are now.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MergeAnnouncementRequest {
    target_universe_id: i64,
    #[serde(default = "default_true")]
    dry_run: bool,
    /// Hours until what still flies is brought home.
    #[serde(default = "default_landing_hours")]
    landing_hours: i64,
    /// Start the merge as soon as nothing is under way.
    #[serde(default = "default_true")]
    start_automatically: bool,
    /// Shown to players instead of the standard text.
    #[serde(default)]
    text: LocalizedText,
}

fn default_landing_hours() -> i64 {
    DEFAULT_LANDING_HOURS
}

async fn create_handler(
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
    payload: Result<Json<CreateRequest>, JsonRejection>,
) -> Response {
    answer(
        async {
            let database = database.ok_or_else(unavailable)?;
            let request = body(payload)?;
            let row = database
                .create_universe(
                    UniverseCreateInput {
                        name: request.name,
                        speed: request.speed,
                        registration_open: request.registration_open,
                        seed: request.seed,
                    },
                    actor(&user)?,
                )
                .await
                .map_err(write_error)?;
            Ok(success(staff_view(row)))
        }
        .await,
    )
}

async fn change(
    database: Option<Database>,
    user: &platform_auth::AuthUser,
    id: i64,
    change: impl FnOnce() -> Result<UniverseChange, Rejection>,
) -> Response {
    answer(
        async {
            let database = database.ok_or_else(unavailable)?;
            let row = database
                .change_universe(id, change()?, actor(user)?)
                .await
                .map_err(write_error)?;
            Ok(success(staff_view(row)))
        }
        .await,
    )
}

async fn seed_handler(
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i64>,
    payload: Result<Json<SeedRequest>, JsonRejection>,
) -> Response {
    change(database, &user, id, || {
        Ok(UniverseChange::Seed(body(payload)?.seed))
    })
    .await
}

async fn registration_handler(
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i64>,
    payload: Result<Json<RegistrationRequest>, JsonRejection>,
) -> Response {
    change(database, &user, id, || {
        Ok(UniverseChange::Registration(body(payload)?.open))
    })
    .await
}

async fn speed_handler(
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i64>,
    payload: Result<Json<SpeedRequest>, JsonRejection>,
) -> Response {
    change(database, &user, id, || {
        let request = body(payload)?;
        if request.speed.is_none() && request.fleet_speed_multiplier.is_none() {
            return Err(bad_request("Send speed, fleetSpeedMultiplier or both").into());
        }
        Ok(UniverseChange::Speed {
            speed: request.speed,
            // A cast saturates, so any absurd number still fails the range check.
            fleet_speed_multiplier_milli: request
                .fleet_speed_multiplier
                .map(|factor| (factor * 1_000.0).round() as i64),
        })
    })
    .await
}

async fn announcement_handler(
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i64>,
    payload: Result<Json<NoticeRequest>, JsonRejection>,
) -> Response {
    change(database, &user, id, || {
        Ok(UniverseChange::Announcement(body(payload)?.text))
    })
    .await
}

async fn maintenance_start_handler(
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i64>,
    payload: Result<Json<NoticeRequest>, JsonRejection>,
) -> Response {
    change(database, &user, id, || {
        Ok(UniverseChange::State {
            next: UniverseState::Maintenance,
            notice: body(payload)?.text,
        })
    })
    .await
}

async fn maintenance_stop_handler(
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i64>,
) -> Response {
    answer(
        async {
            // Only ends maintenance; opening a closed universe is a life cycle
            // change with its own permission.
            let known = database
                .as_ref()
                .ok_or_else(unavailable)?
                .universe_play_access(id)
                .await
                .map_err(fault)?;
            match known {
                UniversePlayAccess::Maintenance { .. } => {}
                UniversePlayAccess::Unknown => return Err(not_found("Universe not found").into()),
                _ => return Err(conflict("The universe is not in maintenance").into()),
            }
            Ok(change(database, &user, id, || {
                Ok(UniverseChange::State {
                    next: UniverseState::Online,
                    notice: LocalizedText::new(),
                })
            })
            .await)
        }
        .await,
    )
}

async fn lifecycle_handler(
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i64>,
    payload: Result<Json<LifecycleRequest>, JsonRejection>,
) -> Response {
    change(database, &user, id, || {
        let request = body(payload)?;
        let next = UniverseState::parse(&request.state)
            .ok_or_else(|| bad_request("state must be creating, online, maintenance or closed"))?;
        Ok(UniverseChange::State {
            next,
            notice: request.text,
        })
    })
    .await
}

/// A merge changes both universes in one transaction, so they must be in one
/// database. This says where they are if they are not.
async fn require_one_shard(
    accounts: Option<Extension<AccountRepository>>,
    source: i64,
    target: i64,
) -> Result<(), Rejection> {
    let Some(Extension(accounts)) = accounts else {
        return Ok(());
    };
    if accounts.several_shards().is_none() {
        return Ok(());
    }
    let mut places = Vec::new();
    for universe_id in [source, target] {
        let place = accounts
            .for_universe(universe_id)
            .await
            .map_err(|error| fault(format!("{error:?}")))?
            .and_then(|accounts| Some(accounts.shard()?.shard_id().to_string()))
            .ok_or_else(|| not_found("Universe not found"))?;
        places.push(place);
    }
    if places[0] == places[1] {
        return Ok(());
    }
    Err((
        StatusCode::CONFLICT,
        Json(json!({
            "success": false,
            "code": "merge_across_shards",
            "error": "The universes are in different databases. Move one of them first",
            "sourceShardId": places[0],
            "targetShardId": places[1],
        })),
    )
        .into_response()
        .into())
}

async fn merge_handler(
    Extension(database): Extension<Option<Database>>,
    accounts: Option<Extension<AccountRepository>>,
    AuthUser(user): AuthUser,
    session: Option<Extension<LiveSession>>,
    Path(id): Path<i64>,
    payload: Result<Json<MergeRequest>, JsonRejection>,
) -> Response {
    answer(
        async {
            let database = database.ok_or_else(unavailable)?;
            let request = body(payload)?;
            let target = request.target_universe_id;
            require_one_shard(accounts, id, target).await?;
            if request.dry_run {
                let plan = database
                    .plan_universe_merge(id, target)
                    .await
                    .map_err(merge_error)?;
                return Ok(success(json!({"merged": false, "plan": plan_view(&plan)})));
            }
            let plan_id = request
                .plan_id
                .ok_or_else(|| bad_request("planId from the dry run is required"))?;
            require_recent_proof(session.as_deref())?;
            let started = database
                .start_universe_merge(id, target, &plan_id, actor(&user)?)
                .await
                .map_err(merge_error)?;
            let mut answer = success(json!({
                "merged": false, "progress": progress_view(&started),
            }));
            *answer.status_mut() = StatusCode::ACCEPTED;
            Ok(answer)
        }
        .await,
    )
}

/// Universes in play cannot be merged, and maintenance would hold their fleets.
/// This stops new launches and lets everything land first.
async fn merge_announcement_handler(
    Extension(database): Extension<Option<Database>>,
    accounts: Option<Extension<AccountRepository>>,
    AuthUser(user): AuthUser,
    session: Option<Extension<LiveSession>>,
    Path(id): Path<i64>,
    payload: Result<Json<MergeAnnouncementRequest>, JsonRejection>,
) -> Response {
    answer(
        async {
            let database = database.ok_or_else(unavailable)?;
            let request = body(payload)?;
            let target = request.target_universe_id;
            require_one_shard(accounts, id, target).await?;
            if request.dry_run {
                let (plan, landing) = database
                    .plan_universe_landing(id, target)
                    .await
                    .map_err(merge_error)?;
                return Ok(success(json!({
                    "announced": false, "plan": plan_view(&plan),
                    "underWay": landing_view(&landing),
                    "landingHours": {"min": MIN_LANDING_HOURS, "max": MAX_LANDING_HOURS,
                                     "default": DEFAULT_LANDING_HOURS},
                })));
            }
            require_recent_proof(session.as_deref())?;
            let announced = database
                .announce_universe_merge(
                    id,
                    target,
                    &UniverseLandingInput {
                        landing_hours: request.landing_hours,
                        starts_automatically: request.start_automatically,
                        text: request.text,
                    },
                    actor(&user)?,
                )
                .await
                .map_err(merge_error)?;
            let mut view = progress_view(&announced);
            view["landing"] = landing_progress(&database, &announced).await?;
            let mut answer = success(json!({"announced": true, "progress": view}));
            *answer.status_mut() = StatusCode::ACCEPTED;
            Ok(answer)
        }
        .await,
    )
}

fn landing_view(landing: &UniverseLanding) -> Value {
    json!({
        "fleets": landing.fleets, "stuckFleets": landing.stuck_fleets,
        "missiles": landing.missiles, "jointAttacks": landing.joint_attacks,
        "listings": landing.listings, "lastHomeAt": landing.last_home_at_unix,
    })
}

/// Null once the merge has started.
async fn landing_progress(
    database: &Database,
    merge: &UniverseMergeProgress,
) -> Result<Value, Rejection> {
    if merge.phase != UniverseMergePhase::Announced {
        return Ok(Value::Null);
    }
    let landing = database
        .universe_landing(merge.source_id, merge.target_id)
        .await
        .map_err(merge_error)?;
    Ok(json!({
        "until": merge.landing_until_unix,
        "startsAutomatically": merge.starts_automatically,
        "isOver": landing.is_over(),
        "underWay": landing_view(&landing),
    }))
}

async fn merge_progress_handler(
    Extension(database): Extension<Option<Database>>,
    Path(id): Path<i64>,
) -> Response {
    answer(
        async {
            let database = database.ok_or_else(unavailable)?;
            let merge = database
                .universe_merge_progress(id)
                .await
                .map_err(merge_error)?
                .ok_or_else(|| not_found("This universe was never part of a merge"))?;
            let mut view = progress_view(&merge);
            view["landing"] = landing_progress(&database, &merge).await?;
            Ok(success(json!({
                "merged": merge.phase == UniverseMergePhase::Done, "progress": view,
            })))
        }
        .await,
    )
}

/// Until players have changed over, a merge can be given up.
async fn merge_cancel_handler(
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i64>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let reason = format!("cancelled by {} (user {})", user.username, user.user_id);
    match database.cancel_universe_merge(id, &reason).await {
        Ok(merge) => success(json!({"merged": false, "progress": progress_view(&merge)})),
        Err(UniverseMergeError::NotFound) => not_found("No merge of this universe is running"),
        Err(UniverseMergeError::Running(_)) => {
            conflict("The players have changed over; this merge can only go on")
        }
        Err(error) => merge_error(error),
    }
}

fn progress_view(merge: &UniverseMergeProgress) -> Value {
    json!({
        "mergeId": merge.merge_id,
        "sourceUniverseId": merge.source_id,
        "targetUniverseId": merge.target_id,
        "phase": merge.phase.as_str(),
        "canCancel": merge.switched_at_unix.is_none() && merge.completed_at_unix.is_none()
            && merge.cancelled_at_unix.is_none(),
        "planets": {"settled": merge.planets_settled, "total": merge.planets_total},
        "rows": {"moved": merge.rows_moved, "total": merge.rows_total},
        "notices": {"sent": merge.notices_sent, "total": merge.notices_total},
        "requestedAtUnix": merge.requested_at_unix,
        "updatedAtUnix": merge.updated_at_unix,
        "switchedAtUnix": merge.switched_at_unix,
        "completedAtUnix": merge.completed_at_unix,
        "cancelledAtUnix": merge.cancelled_at_unix,
        "cancelReason": merge.cancel_reason,
        "lastError": merge.last_error,
        "failures": merge.failures,
        "movedRows": merge.moved_rows,
        "totals": merge.totals,
    })
}

fn merge_error(error: UniverseMergeError) -> Response {
    let refused = |code: &str, message: &str, plan: &UniverseMergePlan| {
        (
            StatusCode::CONFLICT,
            Json(json!({
                "success": false, "code": code, "error": message, "plan": plan_view(plan),
            })),
        )
            .into_response()
    };
    match error {
        UniverseMergeError::SameUniverse => bad_request("A universe cannot be merged into itself"),
        UniverseMergeError::NotFound => not_found("Universe not found"),
        UniverseMergeError::Invalid(message) => bad_request(&message),
        UniverseMergeError::Blocked(plan) => {
            refused("merge_blocked", "The merge cannot run now", &plan)
        }
        UniverseMergeError::PlanChanged(plan) => refused(
            "merge_plan_changed",
            "The universes changed since the dry run; review the new plan",
            &plan,
        ),
        UniverseMergeError::Running(merge) => (
            StatusCode::CONFLICT,
            Json(json!({
                "success": false, "code": "merge_running",
                "error": "Another merge is not finished", "progress": progress_view(&merge),
            })),
        )
            .into_response(),
        UniverseMergeError::NotConserved(difference) => {
            tracing::error!(%difference, "a universe merge was undone");
            conflict(&format!("The merge was undone: {difference}"))
        }
        UniverseMergeError::Busy => service_unavailable("The shard is busy, try again"),
        UniverseMergeError::Database(error) => fault(error),
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use platform_db::AccountCreateInput;
    use platform_testkit::TestDatabase;
    use tower::ServiceExt;

    use super::*;

    /// The routes as a superadmin reaches them behind the middleware, who
    /// confirmed the password `proof_age` seconds ago.
    fn as_superadmin(database: &Database, proof_age: i64) -> Router {
        as_actor(database, proof_age, 7)
    }

    fn as_actor(database: &Database, proof_age: i64, user: i32) -> Router {
        let now = 1_900_000_000;
        let claims = platform_auth::Claims {
            iss: String::new(),
            aud: Vec::new(),
            sub: user.to_string(),
            username: "Root".to_string(),
            email: None,
            role: "superadmin".to_string(),
            universe_id: Some(1),
            exp: now,
            iat: now,
            jti: String::new(),
            purpose: "access".to_string(),
            scopes: Vec::new(),
            sid: None,
            auth_epoch: 0,
        };
        let session = LiveSession {
            role: "superadmin".to_string(),
            restricted: false,
            proof_age_seconds: Some(proof_age),
            second_factor_verified: true,
            second_factor_enrolled: true,
            conditions: Default::default(),
            seasonal: false,
            staff_site: false,
        };
        router()
            .layer(Extension(Some(database.clone())))
            .layer(Extension(claims))
            .layer(Extension(session))
    }

    async fn send(app: &Router, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    async fn register(database: &Database, name: &str) {
        database
            .register_account_with_starting_state(AccountCreateInput {
                username: name.to_string(),
                email: format!("{name}@example.test"),
                password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn universe_feed_tracks_only_seen_publications_and_scoped_events() {
        let db = TestDatabase::create().await;
        let database = db.database();
        register(&database, "Ada").await;
        register(&database, "Rio").await;
        let sql = db.client().await;
        let ids = sql
            .query(
                "SELECT id FROM users WHERE username IN ('Ada','Rio') ORDER BY username",
                &[],
            )
            .await
            .unwrap();
        let ada: i32 = ids[0].get(0);
        let rio: i32 = ids[1].get(0);
        let app = as_actor(&database, 30, ada);
        let path = "/api/universe-feed";
        let read = "/api/universe-feed/read";
        let count = "/api/universe-feed/unread";
        let notice = "/api/universe/1/announcement";
        let (status, reply) = send(&app, "PATCH", notice, json!({"text":{"en-US":"First"}})).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        let (status, first) = send(&app, "GET", path, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{first}");
        let info = &first["data"];
        assert_eq!(info["unread"], 1);
        assert!(info["universe"]["rules"].is_object());
        assert_eq!(info["universe"]["id"], 1);
        assert!(info["universe"].get("seed").is_none());
        let seen = &info["announcements"][0]["id"];
        let (status, _) = send(&app, "PATCH", notice, json!({"text":{"en-US":"Second"}})).await;
        assert_eq!(status, StatusCode::OK);
        for _ in 0..2 {
            let (status, result) = send(&app, "POST", read, json!({"ids":[seen, seen]})).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(result["data"], json!({"unread":1}));
        }
        let (_, other) = send(&as_actor(&database, 30, rio), "GET", count, Value::Null).await;
        assert_eq!(other["data"]["unread"], 2);
        let (_, feed) = send(&app, "GET", path, Value::Null).await;
        assert_eq!(
            feed["data"]["announcements"][1]["message"]["en-US"],
            "First"
        );
        assert_eq!(feed["data"]["announcements"][1]["unread"], false);
        assert_eq!(feed["data"]["announcements"][0]["unread"], true);
        let (status, _) = send(&app, "POST", read, json!({"ids":[seen],"universeId":2})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = send(&app, "PATCH", notice, json!({"text":{}})).await;
        assert_eq!(status, StatusCode::OK);
        sql.execute("INSERT INTO timed_player_events(universe_id,title,message,starts_at,ends_at,reward_dm,player_ids)
                     VALUES (1,'For Ada','Visible',now(),now()+interval '1 hour',0,ARRAY[$1::int]),
                            (1,'For Rio','Private',now(),now()+interval '1 hour',0,ARRAY[$2::int]),
                            (1,'Future','Later',now()+interval '1 day',now()+interval '2 days',0,'{}')",
                    &[&ada,&rio]).await.unwrap();
        let (_, result) = send(&app, "GET", path, Value::Null).await;
        let live = result["data"]["announcements"].as_array().unwrap();
        assert_eq!(live.len(), 1);
        assert_eq!(live[0]["message"], "Visible");
        assert!(live[0].get("playerIds").is_none());
        sql.batch_execute(
            "INSERT INTO universes(name,speed,registration_open,state,launch_at)
          VALUES ('Nova',2,false,'online',now()+interval '2 days')",
        )
        .await
        .unwrap();
        let (_, future) = send(&app, "GET", path, Value::Null).await;
        let launch = &future["data"]["announcements"][1];
        assert_eq!(launch["kind"], "launch");
        assert_eq!(launch["title"], "Nova");
        assert_eq!(launch["unread"], true);
        let (_, read_back) = send(&app, "POST", read, json!({"ids":[launch["id"]]})).await;
        assert_eq!(read_back["data"]["unread"], 1);
        sql.batch_execute(
            "UPDATE universes SET launch_at=now()+interval '3 days' WHERE name='Nova'",
        )
        .await
        .unwrap();
        let (_, changed) = send(&app, "GET", count, Value::Null).await;
        assert_eq!(changed["data"]["unread"], 2);
        sql.batch_execute("UPDATE universes SET launch_at=NULL WHERE name='Nova'")
            .await
            .unwrap();
        let (_, canceled) = send(&app, "GET", count, Value::Null).await;
        assert_eq!(canceled["data"]["unread"], 1);

        let pins = json!([
            {"id": 5, "playerIds": [ada], "text":{"en-US":"Selected only"}, "mode":"dismissible", "createdAt":1},
            {"id": 6, "playerIds": [], "text":{"en-US":"Everybody"}, "mode":"fixed", "createdAt":2},
            {"id": 7, "playerIds": [rio], "text":{"en-US":"Rio only"}, "mode":"feed", "createdAt":3}
        ]);
        sql.execute(
            "UPDATE universes SET player_notices=$1 WHERE id=1",
            &[&pins],
        )
        .await
        .unwrap();
        let (_, mine) = send(&app, "GET", path, Value::Null).await;
        assert!(!mine.to_string().contains("Rio only"));
        assert!(!mine.to_string().contains("playerIds"));
        let mine = &mine["data"]["pins"];
        assert_eq!(mine.as_array().unwrap().len(), 2);
        let pin_ids = json!([mine[0]["id"], mine[1]["id"]]);
        let (_, marked) = send(&app, "POST", read, json!({"ids":pin_ids})).await;
        assert_eq!(&marked["data"]["pins"], mine);
        let (_, dismissed) = send(&app, "POST", read, json!({"ids":pin_ids,"dismiss":true})).await;
        assert_eq!(dismissed["data"]["pins"], json!([mine[0]]));
        assert_eq!(dismissed["data"]["unread"], 1);
        let (_, later) = send(&app, "GET", count, Value::Null).await;
        assert_eq!(later["data"], dismissed["data"]);
        let (_, theirs) = send(&as_actor(&database, 30, rio), "GET", path, Value::Null).await;
        assert!(!theirs.to_string().contains("Selected only"));
        assert!(theirs.to_string().contains("Rio only"));
        assert_eq!(theirs["data"]["pins"].as_array().unwrap().len(), 1);
        let (_, public) = send(&app, "GET", "/api/universe", Value::Null).await;
        assert!(!public.to_string().contains("Selected only"));
        let mismatch = UniverseActor {
            user_id: ada,
            universe_id: Some(2),
        };
        assert!(database
            .universe_feed(mismatch, None, true)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn a_merge_is_planned_first_and_needs_a_recent_sign_in() {
        let db = TestDatabase::create().await;
        let database = db.database();
        let app = as_superadmin(&database, 30);
        register(&database, "Ada").await;
        let (_, body) = send(
            &app,
            "POST",
            "/api/universe/create",
            json!({"name": "Vega"}),
        )
        .await;
        let vega = &body["data"]["universe"]["id"];
        let lifecycle = format!("/api/universe/{vega}/lifecycle");
        let (status, body) = send(&app, "PATCH", &lifecycle, json!({"state": "online"})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"]["universe"]["registrationOpen"], true);
        let (status, _) = send(&app, "PATCH", &lifecycle, json!({"state": "gone"})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = send(
            &app,
            "PATCH",
            "/api/universe/1/registration",
            json!({"open": false}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        register(&database, "Clara").await;
        // Both on the same place of their universe.
        db.client()
            .await
            .batch_execute("UPDATE planets SET galaxy = 1, system = 1, position = 1")
            .await
            .unwrap();

        let merge = format!("/api/universe/{vega}/merge");
        let dry = json!({"targetUniverseId": 1});
        let (status, body) = send(&app, "PATCH", &merge, dry.clone()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"]["merged"], false);
        assert_eq!(body["data"]["plan"]["canRun"], false);
        let run = |plan: &Value| json!({"targetUniverseId": 1, "dryRun": false, "planId": plan});
        let blocked = run(&body["data"]["plan"]["planId"]);
        let (status, body) = send(&app, "PATCH", &merge, blocked).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["code"], "merge_blocked");

        for id in [&json!(1), vega] {
            let uri = format!("/api/universe/{id}/maintenance/start");
            let (status, _) = send(&app, "POST", &uri, json!({})).await;
            assert_eq!(status, StatusCode::OK);
        }
        let (_, body) = send(&app, "PATCH", &merge, dry).await;
        let plan = &body["data"]["plan"];
        assert_eq!(plan["canRun"], true, "{plan}");
        assert_eq!(plan["relocatedPlanets"][0]["owner"], "Clara");
        assert_eq!(
            plan["relocatedPlanets"][0]["to"],
            json!({"galaxy": 1, "system": 1, "position": 2})
        );

        let (status, _) = send(&app, "PATCH", &merge, run(&Value::Null)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, body) = send(&app, "PATCH", &merge, run(&json!("old"))).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["code"], "merge_plan_changed");
        let old_session = as_superadmin(&database, 3_600);
        let (status, _) = send(&old_session, "PATCH", &merge, run(&plan["planId"])).await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let (status, body) = send(&app, "PATCH", &merge, run(&plan["planId"])).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        assert_eq!(body["data"]["merged"], false);
        assert_eq!(body["data"]["progress"]["phase"], "settling");
        // Neither a second merge nor a change of these universes meanwhile.
        let (status, body) = send(&app, "PATCH", &merge, run(&plan["planId"])).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["code"], "merge_running");
        let stop = "/api/universe/1/maintenance/stop";
        let (status, _) = send(&app, "POST", stop, json!({})).await;
        assert_eq!(status, StatusCode::CONFLICT);

        // Given up, then started again.
        let (status, body) = send(&app, "DELETE", &merge, json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"]["progress"]["phase"], "cancelled");
        let (status, _) = send(&app, "DELETE", &merge, json!({})).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = send(&app, "PATCH", &merge, run(&plan["planId"])).await;
        assert_eq!(status, StatusCode::ACCEPTED);
        while database.advance_universe_merge().await.unwrap().is_some() {
            let (status, body) = send(&app, "GET", &merge, json!({})).await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
        let (_, body) = send(&app, "GET", &merge, json!({})).await;
        assert_eq!(body["data"]["merged"], true, "{body}");
        assert_eq!(body["data"]["progress"]["totals"]["planets.count"], "2");
        assert_eq!(body["data"]["progress"]["planets"]["settled"], 1);
        let (_, body) = send(&app, "GET", "/api/universe", json!({})).await;
        assert_eq!(body["data"][0]["playerCount"], 2);
        assert_eq!(body["data"][1]["state"], "closed");
    }
}
