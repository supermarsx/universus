//! Who may call what.
//!
//! Each module lists its routes in `POLICIES`, and a route has exactly one
//! [`AdminPolicy`]. The guard finds it by method and path for every request; a
//! route without one is refused, and a test fails. To add a route:
//!
//! ```ignore
//! pub const POLICIES: &[RoutePolicy] = &[
//!     RoutePolicy::new("GET", "/api/admin/things", AdminPolicy::requires(Permission::ThingRead)),
//!     RoutePolicy::new("POST", "/api/admin/things/:id/end", AdminPolicy::destructive(Permission::ThingEnd)),
//! ];
//!
//! async fn end_thing(
//!     State(state): State<AppState>,
//!     Extension(staff): Extension<Staff>,
//!     Path(id): Path<i32>,
//!     Json(body): Json<Reason>,
//! ) -> Response {
//!     // The change itself is a `platform_db::StaffAction`.
//!     match state.database.end_thing(&staff.actor, id, &body.reason).await {
//!         Ok(thing) => ok(thing_json(&thing)),
//!         Err(error) => staff_error(error),
//!     }
//! }
//! ```
//!
//! A permission can be limited to universes. The guard only checks that it is
//! held somewhere: a change names its universe in the `StaffTarget`, and a
//! list must be filtered with `staff.access.scope(permission)`.

use std::net::SocketAddr;
use std::sync::OnceLock;

use axum::body::Body;
use axum::extract::{ConnectInfo, MatchedPath, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL};
use axum::http::{HeaderValue, Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_auth::{Permission, SessionRejection, SessionRequirement, FORWARDED_FOR_HEADER};
use platform_db::{
    Database, StaffAccess, StaffActor, StaffError, StaffFactor, StaffSecuritySettings,
    StaffSessionState,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::response::{error, ok, staff_error};
use crate::routing::HomeShard;
use crate::state::AppState;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum AdminPolicy {
    Public,
    /// Any staff account with a live session, even without a second factor.
    /// Only for the steps that open the admin site.
    Staff,
    /// An open admin session, which implies a second factor, and a permission.
    Permission {
        permission: Permission,
        /// Also a sign-in proof within the last minutes (ADM-009).
        step_up: bool,
        /// Shows private data, so the request itself is put on record (ADM-014).
        private: bool,
    },
}

impl AdminPolicy {
    pub const fn requires(permission: Permission) -> Self {
        Self::Permission {
            permission,
            step_up: false,
            private: false,
        }
    }

    pub const fn private_read(permission: Permission) -> Self {
        Self::Permission {
            permission,
            step_up: false,
            private: true,
        }
    }

    pub const fn destructive(permission: Permission) -> Self {
        Self::Permission {
            permission,
            step_up: true,
            private: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct RoutePolicy {
    pub method: &'static str,
    pub path: &'static str,
    pub policy: AdminPolicy,
}

impl RoutePolicy {
    pub const fn new(method: &'static str, path: &'static str, policy: AdminPolicy) -> Self {
        Self {
            method,
            path,
            policy,
        }
    }
}

/// The staff member behind an accepted request.
#[derive(Clone, Debug)]
pub struct Staff {
    /// Pass this to every `platform_db` function that changes something.
    pub actor: StaffActor,
    pub access: StaffAccess,
}

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/session", AdminPolicy::Staff),
    RoutePolicy::new("POST", "/api/admin/session", AdminPolicy::Staff),
    RoutePolicy::new("DELETE", "/api/admin/session", AdminPolicy::Staff),
    RoutePolicy::new("POST", "/api/admin/session/activation", AdminPolicy::Staff),
    RoutePolicy::new("GET", "/api/admin/revision", AdminPolicy::Staff),
    RoutePolicy::new(
        "GET",
        "/api/admin/security/settings",
        AdminPolicy::requires(Permission::SecurityManage),
    ),
    RoutePolicy::new(
        "PUT",
        "/api/admin/security/settings",
        AdminPolicy::destructive(Permission::SecurityManage),
    ),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/admin/session",
            get(session_state).post(open_session).delete(close_session),
        )
        .route("/api/admin/session/activation", post(approve_factor))
        .route("/api/admin/revision", get(revision))
        .route(
            "/api/admin/security/settings",
            get(security_settings).put(change_security_settings),
        )
}

pub(crate) fn policy_of(method: &Method, path: &str) -> Option<AdminPolicy> {
    static TABLE: OnceLock<Vec<RoutePolicy>> = OnceLock::new();
    let method = if *method == Method::HEAD {
        "GET"
    } else {
        method.as_str()
    };
    TABLE
        .get_or_init(crate::route_policies)
        .iter()
        .find(|route| route.method == method && route.path == path)
        .map(|route| route.policy)
}

pub async fn require_staff(
    State(state): State<AppState>,
    mut request: Request<Body>,
    next: Next<Body>,
) -> Response {
    let mut response = match authorize(&state, &mut request).await {
        Ok(staff) => {
            request.extensions_mut().insert(staff);
            next.run(request).await
        }
        Err(refusal) => refusal,
    };
    response
        .headers_mut()
        .entry(CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store, max-age=0"));
    response
}

/// Decides from the database alone. What the token says about roles does not count.
pub(crate) async fn authorize(
    state: &AppState,
    request: &mut Request<Body>,
) -> Result<Staff, Response> {
    let matched = request
        .extensions()
        .get::<MatchedPath>()
        .and_then(|path| Some((policy_of(request.method(), path.as_str())?, path.clone())));
    let Some((policy, matched)) = matched else {
        tracing::error!(method = %request.method(), "admin route without a policy");
        return Err(error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "route_policy_missing",
        ));
    };
    let approved = request
        .extensions()
        .get::<StaffActor>()
        .is_some_and(|actor| actor.second_person().is_some());
    // The person who approves can do nothing about the rights of the other.
    let refused = |status, code| match approved {
        true => error(StatusCode::CONFLICT, "requester_lost_access"),
        false => error(status, code),
    };
    let unauthorized = || refused(StatusCode::UNAUTHORIZED, "Unauthorized");
    // The path only: a query may hold what somebody searched for.
    let route = format!("{} {}", request.method(), request.uri().path());
    let template = format!("{} {}", request.method(), matched.as_str());
    let actor = match request.extensions().get::<StaffActor>().cloned() {
        // The MCP gateway runs this router inside itself and has checked the
        // token; so does an approval of what its owner asked for. No request
        // from outside can carry an extension.
        Some(actor)
            if request.method() == Method::GET || is_tool(request.method(), matched.as_str()) =>
        {
            actor
        }
        Some(_) => return Err(error(StatusCode::FORBIDDEN, "permission_denied")),
        None => actor_of_session(state, request, &template, &route).await?,
    };
    let (home_shard, home) = home_of(state, request);
    let mut access = home
        .staff_access(&actor)
        .await
        .map_err(staff_error)?
        .ok_or_else(unauthorized)?;
    if home_shard != state.shard_id {
        state
            .database
            .follow_merges(&mut access)
            .await
            .map_err(staff_error)?;
    }
    // Then the proof is that of the second person, and `StaffAction` asks for it.
    let second_person = approved || actor.is_rehearsal();
    let refusal = if access.is_staff() {
        refusal(policy, &access, second_person)
    } else {
        Some("permission_denied")
    };
    let actor = if home_shard == state.shard_id {
        actor
    } else if !access.is_staff() {
        // Nothing here stands for a player of another shard.
        return Err(error(StatusCode::FORBIDDEN, "permission_denied"));
    } else {
        // What happens there is on record there, under this name.
        actor
            .introduce(&home, &state.database)
            .await
            .map_err(staff_error)?;
        actor.visiting(&home_shard, &home)
    };
    if let Some(refusal) = refusal {
        // Refused either way, also when it cannot be recorded.
        if let Err(cause) = state
            .database
            .record_staff_refusal(&actor, &template, &route, refusal)
            .await
        {
            tracing::error!(%cause, "a refused admin request was not recorded");
        }
        return Err(refused(StatusCode::FORBIDDEN, refusal));
    }
    if matches!(policy, AdminPolicy::Permission { private: true, .. }) {
        state
            .database
            .record_staff_read(&actor, &access.roles, &route)
            .await
            .map_err(staff_error)?;
    }
    Ok(Staff { actor, access })
}

/// Whether a tool of the staff server changes something with this route.
fn is_tool(method: &Method, path: &str) -> bool {
    platform_mcp::tools_of(platform_policy::Server::Staff)
        .any(|tool| tool.writes && tool.method == method.as_str() && tool.route == path)
}

/// The shard of the account, whose rights and session count everywhere.
pub(crate) fn home_of(state: &AppState, request: &Request<Body>) -> (String, Database) {
    match request.extensions().get::<HomeShard>() {
        Some(home) => (home.shard_id.clone(), home.database.clone()),
        None => (state.shard_id.clone(), state.database.clone()),
    }
}

/// Who the bearer token of a request stands for.
async fn actor_of_session(
    state: &AppState,
    request: &Request<Body>,
    template: &str,
    route: &str,
) -> Result<StaffActor, Response> {
    let unauthorized = || error(StatusCode::UNAUTHORIZED, "Unauthorized");
    let token = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(platform_auth::extract_bearer_token)
        .ok_or_else(unauthorized)?
        .to_string();
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|peer| peer.0.ip());
    let forwarded: Vec<String> = request
        .headers()
        .get_all(FORWARDED_FOR_HEADER)
        .iter()
        .filter_map(|value| value.to_str().ok().map(str::to_string))
        .collect();
    let address = match peer {
        Some(peer) => Some(
            state
                .proxies
                .client_address(peer, forwarded.iter().map(String::as_str))
                .await
                .to_string(),
        ),
        None => None,
    };
    let config = platform_auth::AuthConfig::from_env();
    let home = home_of(state, request).1;
    let accepted =
        platform_auth::authenticate_session(&config, &home, &token, SessionRequirement::default())
            .await;
    let accepted = match accepted {
        Ok(accepted) => accepted,
        Err(rejection) => {
            if let SessionRejection::Unavailable(cause) = &rejection {
                tracing::error!(%cause, "session check failed");
            }
            // The session is live, but its account may not come here.
            if rejection.status() == 403 {
                if let Ok(claims) = platform_auth::validate_token(&config, &token) {
                    home.note_refused_caller(&claims, address, template, route, rejection.code())
                        .await;
                }
            }
            return Err(error(
                StatusCode::from_u16(rejection.status()).unwrap_or(StatusCode::UNAUTHORIZED),
                rejection.message(),
            ));
        }
    };
    let (Ok(user_id), Some(session_id)) = (
        accepted.claims.sub.parse::<i32>(),
        accepted.claims.sid.as_deref(),
    ) else {
        // A service token stands for no person.
        return Err(error(StatusCode::FORBIDDEN, "permission_denied"));
    };
    let seen = request
        .headers()
        .get(platform_auth::SEEN_REVISION_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    Ok(StaffActor::session(user_id, session_id, address).having_seen(seen))
}

fn refusal(policy: AdminPolicy, access: &StaffAccess, second_person: bool) -> Option<&'static str> {
    if !access.address_allowed {
        return Some("address_not_allowed");
    }
    let AdminPolicy::Permission {
        permission,
        step_up,
        ..
    } = policy
    else {
        return None;
    };
    if let Some(step) = missing_step(access) {
        return Some(step);
    }
    if access.scope(permission).is_none() {
        return Some("permission_denied");
    }
    (step_up && !second_person && !access.recently_proved).then_some("step_up_required")
}

/// What still separates a staff account from an open admin session.
pub(crate) fn missing_step(access: &StaffAccess) -> Option<&'static str> {
    match (access.factor, access.session) {
        (StaffFactor::NotEnrolled, _) => Some("second_factor_enrolment_required"),
        (StaffFactor::NotApproved, _) => Some("activation_code_required"),
        (StaffFactor::NotVerified, _) => Some("second_factor_required"),
        (StaffFactor::Verified, StaffSessionState::NotOpened) => Some("admin_session_required"),
        (StaffFactor::Verified, StaffSessionState::Expired) => Some("admin_session_expired"),
        (StaffFactor::Verified, StaffSessionState::Open) => None,
    }
}

/// Tells the admin site which step to show, and which parts the roles allow.
async fn session_state(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    home: Option<Extension<HomeShard>>,
) -> Response {
    let next_step = missing_step(&staff.access);
    // Before the second factor, the answer says nothing about the account's power.
    let open = next_step.is_none();
    let review = open.then(|| {
        let universe = staff.access.universe_id;
        json!({
            "userId": staff.access.user_id,
            "universeId": universe,
            "shard": home.as_ref().map_or(&state.shard_id, |h| &h.shard_id),
            "player": staff.access.allows_in(Permission::UserRead, universe),
            "chat": staff.access.allows_in(Permission::ContentModerate, universe),
        })
    });
    ok(json!({
        "review": review,
        "open": open,
        "nextStep": next_step,
        "stepUpNeeded": !staff.access.recently_proved,
        "mayResume": !open && staff.access.factor == StaffFactor::Verified && staff.access.may_open,
        "roles": if open { staff.access.roles.clone() } else { Vec::new() },
        "permissions": if open { staff.access.permission_names() } else { Vec::new() },
        "idleSeconds": staff.access.times.map(|times| times.idle_seconds),
        "endsInSeconds": staff.access.times.map(|times| times.ends_in_seconds),
    }))
}

/// The state of the data now. A page reads it before its data and sends it back
/// with a change, which is then refused if somebody else was faster.
async fn revision(State(state): State<AppState>, Extension(staff): Extension<Staff>) -> Response {
    if let Some(step) = missing_step(&staff.access) {
        return error(StatusCode::FORBIDDEN, step);
    }
    match state.database.staff_revision().await {
        Ok(revision) => ok(json!({ "revision": revision })),
        Err(refused) => staff_error(refused),
    }
}

async fn open_session(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
) -> Response {
    if let Some(
        step @ ("second_factor_enrolment_required"
        | "activation_code_required"
        | "second_factor_required"),
    ) = missing_step(&staff.access)
    {
        return error(StatusCode::FORBIDDEN, step);
    }
    match state.database.open_staff_session(&staff.actor).await {
        Ok(()) => ok(json!({"open": true})),
        Err(refused) => staff_error(refused),
    }
}

async fn close_session(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
) -> Response {
    match state.database.close_staff_session(&staff.actor).await {
        Ok(_) => ok(json!({"open": false})),
        Err(refused) => staff_error(refused),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ActivationBody {
    code: String,
}

async fn approve_factor(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<ActivationBody>,
) -> Response {
    match state
        .database
        .approve_staff_factor(&staff.actor, &body.code)
        .await
    {
        Ok(()) => ok(json!({"approved": true})),
        Err(refused) => staff_error(refused),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SecuritySettingsBody {
    idle_minutes: i32,
    absolute_minutes: i32,
    step_up_seconds: i32,
    allowed_networks: Vec<String>,
    daily_grant_limit: i32,
    reason: String,
}

async fn security_settings(State(state): State<AppState>) -> Response {
    settings_response(state.database.staff_security_settings().await)
}

async fn change_security_settings(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<SecuritySettingsBody>,
) -> Response {
    let settings = StaffSecuritySettings {
        idle_minutes: body.idle_minutes,
        absolute_minutes: body.absolute_minutes,
        step_up_seconds: body.step_up_seconds,
        allowed_networks: body.allowed_networks,
        daily_grant_limit: body.daily_grant_limit,
    };
    settings_response(
        state
            .database
            .set_staff_security_settings(&staff.actor, &settings, &body.reason)
            .await,
    )
}

fn settings_response(result: Result<StaffSecuritySettings, StaffError>) -> Response {
    let body: Result<Value, StaffError> = result.map(|settings| {
        json!({
            "idleMinutes": settings.idle_minutes,
            "absoluteMinutes": settings.absolute_minutes,
            "stepUpSeconds": settings.step_up_seconds,
            "allowedNetworks": settings.allowed_networks,
            "dailyGrantLimit": settings.daily_grant_limit,
        })
    });
    match body {
        Ok(settings) => ok(settings),
        Err(refused) => staff_error(refused),
    }
}
