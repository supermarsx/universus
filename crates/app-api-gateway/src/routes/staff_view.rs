//! Staff who look at the game as a player see it (ACT-011, ACT-012).
//!
//! The token of a view has a session id that is in no session table, so it is
//! good for nothing but this gateway, and here only for the reads in
//! [`READABLE`]. The guard checks that before any handler runs.

use std::net::SocketAddr;

use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, MatchedPath};
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_auth::{bot_staff_route, AuthConfig, Claims, LiveSession};
use platform_db::STAFF_VIEW_PREFIX;
use serde::Deserialize;
use serde_json::json;

use crate::accounts::AccountRepository;
use crate::auth_guard::refusal;
use crate::authorization::{
    admit_staff_change, record_outcome, rule, ActorPolicy, RouteAuthorization,
};
use crate::response::{bad_request, internal_error, service_unavailable, success, unauthorized};

/// Set on every answer to a view, so that the page can never forget the banner.
pub const VIEW_HEADER: &str = "x-universus-staff-view";
pub const OPEN_PATH: &str = "/api/auth/staff-view/open";
pub const END_PATH: &str = "/api/auth/staff-view/end";
/// A service without a database asks here whether a change by staff may begin,
/// and tells below it how the change ended.
pub const STAFF_ADMISSION_PATH: &str = "/api/staff-changes";

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/auth/staff-view", ActorPolicy::Player),
    rule!("POST", "/api/auth/staff-view/open", ActorPolicy::Public),
    // Under /api/auth/, so that a restricted account cannot avoid the record.
    rule!("POST", "/api/auth/staff-refusals", ActorPolicy::Player),
    // Public, because a view as a session changes nothing: the signed token of
    // the view in the body is the proof, as the code is for opening.
    rule!("POST", "/api/auth/staff-view/end", ActorPolicy::Public),
    rule!("POST", "/api/staff-changes", ActorPolicy::SuperAdmin),
    rule!(
        "POST",
        "/api/staff-changes/outcome",
        ActorPolicy::SuperAdmin
    ),
];

/// What a view shows: the game. Left out on purpose are messages and chat,
/// notifications, applications and invitations (texts from other players), the
/// shop and payments, privacy, and everything about signing in. A new route is
/// hidden until somebody adds it here.
const READABLE: &[&str] = &[
    "/api/auth/staff-view",
    "/api/users/me",
    "/api/users/:user_id/profile",
    "/api/leaderboard",
    "/api/leaderboard/players",
    "/api/leaderboard/alliances",
    "/api/account/resources",
    "/api/account/vacation",
    "/api/meta/balance",
    "/meta/balance",
    "/api/planets",
    "/api/planets/:planet_id",
    "/api/planets/:planet_id/buildings",
    "/api/planets/:planet_id/build-queue",
    "/api/planets/:planet_id/energy",
    "/api/planets/:planet_id/resources",
    "/api/planets/:planet_id/space-dock",
    "/api/moons",
    "/api/moons/:planet_id",
    "/api/moons/id/:moon_id",
    "/api/moons/public/:moon_id",
    "/api/moons/destroy-chance",
    "/api/moons/:moon_id/buildings",
    "/api/moons/:moon_id/build-queue",
    "/api/moons/:moon_id/units",
    "/api/moons/:moon_id/unit-queue",
    "/api/shipyard/:planet_id/build-options",
    "/api/shipyard/:planet_id/queue",
    "/api/research",
    "/api/research/costs",
    "/api/research/queue",
    "/api/research/tech-tree",
    "/api/fleet",
    "/api/fleet/past",
    "/api/fleet/incoming",
    "/api/acs",
    "/api/acs/settings",
    "/api/fleet/:fleet_id",
    "/api/fleet/:fleet_id/events",
    "/api/missiles",
    "/api/galaxy",
    "/api/galaxy/colonies",
    "/api/galaxy/:galaxy/:system",
    "/api/galaxy/:galaxy/:system/:position",
    "/api/debris",
    "/api/debris/:id",
    "/api/debris/location/:galaxy/:system/:position",
    "/api/debris/system/stats",
    "/api/alliances",
    "/api/alliances/:alliance_id",
    "/api/alliances/:alliance_id/members",
    "/api/alliance",
    "/api/alliance/members",
    "/api/alliance/ranks",
    "/api/alliance/diplomacy",
    "/api/alliance/treasury",
    "/api/marketplace/listings",
    "/api/marketplace/listings/:id",
    "/api/marketplace/my-history",
    "/api/marketplace/my-listings",
    "/api/themes/current",
];

pub fn router() -> Router {
    Router::new()
        .route("/api/auth/staff-view", get(state_handler))
        .route("/api/auth/staff-view/open", post(open_handler))
        .route("/api/auth/staff-refusals", post(refusal_handler))
        .route("/api/auth/staff-view/end", post(end_handler))
        .route("/api/staff-changes", post(admission_handler))
        .route("/api/staff-changes/outcome", post(outcome_handler))
}

pub fn is_view(claims: &Claims) -> bool {
    claims
        .sid
        .as_deref()
        .is_some_and(|session| session.starts_with(STAFF_VIEW_PREFIX))
}

/// The refusal of everything but the reads above.
pub fn view_refusal(method: &Method, path: Option<&MatchedPath>) -> Option<Response> {
    let reads = matches!(*method, Method::GET | Method::HEAD);
    if reads && path.is_some_and(|path| READABLE.contains(&path.as_str())) {
        return None;
    }
    // Services without a database ask here whether a session is alive. For them
    // a view is none.
    if path.is_some_and(|path| path.as_str() == "/api/auth/session") {
        return Some(unauthorized("Unauthorized"));
    }
    Some(refusal(
        StatusCode::FORBIDDEN,
        "read_only_view",
        if reads {
            "This part of the account is hidden from staff"
        } else {
            "Nothing can be changed while you look at the game as a player"
        },
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OpenBody {
    code: String,
    universe_id: i64,
}

/// Exchanges the code from the admin site for a token. There is no refresh
/// token: the view ends with it, or before.
async fn open_handler(
    Extension(accounts): Extension<AccountRepository>,
    payload: Result<Json<OpenBody>, JsonRejection>,
) -> Response {
    let Ok(Json(body)) = payload else {
        return bad_request("code and universeId are required");
    };
    let unavailable = |cause: String| {
        tracing::error!(%cause, "opening a staff view failed");
        service_unavailable("The view cannot be opened now")
    };
    let accounts = match accounts.for_universe(body.universe_id).await {
        Ok(Some(accounts)) => accounts,
        Ok(None) => return expired(),
        Err(cause) => return unavailable(format!("{cause:?}")),
    };
    let database = match accounts.durable() {
        Ok(database) => database,
        Err(cause) => return unavailable(format!("{cause:?}")),
    };
    let shards = accounts.several_shards();
    let view = match database.open_staff_view(&body.code, shards).await {
        Ok(Some(view)) if view.universe_id == body.universe_id => view,
        Ok(_) => return expired(),
        Err(cause) => return unavailable(cause.to_string()),
    };
    // Without the address of the player (ACT-012).
    let token = platform_auth::generate_session_token_with_email(
        &AuthConfig::from_env(),
        &view.user_id.to_string(),
        &view.username,
        None,
        "player",
        Some(view.universe_id),
        &view.view_id,
        view.auth_epoch,
    );
    match token {
        Ok(token) => success(json!({
            "accessToken": token,
            "readOnly": true,
            "playerId": view.user_id,
            "playerName": view.username,
            "endsAtUnix": view.ends_at_unix,
        })),
        Err(cause) => {
            tracing::error!(%cause, "signing the token of a staff view failed");
            internal_error("The view cannot be opened now")
        }
    }
}

fn expired() -> Response {
    refusal(
        StatusCode::FORBIDDEN,
        "view_code_invalid",
        "This link was used already or is too old",
    )
}

/// What the banner says. An ordinary session gets `active: false`.
async fn state_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(claims): Extension<Claims>,
) -> Response {
    if !is_view(&claims) {
        return success(json!({"active": false}));
    }
    let view = match accounts.durable() {
        Ok(database) => database
            .live_staff_view(
                &claims.sub,
                claims.universe_id,
                claims.sid.as_deref().unwrap_or_default(),
                accounts.several_shards(),
            )
            .await
            .map_err(|cause| cause.to_string()),
        Err(cause) => Err(format!("{cause:?}")),
    };
    match view {
        Ok(Some((view, _))) => success(json!({
            "active": true,
            "readOnly": true,
            "playerId": view.user_id,
            "playerName": view.username,
            "endsAtUnix": view.ends_at_unix,
        })),
        Ok(None) => success(json!({"active": false})),
        Err(cause) => {
            tracing::error!(%cause, "reading a staff view failed");
            service_unavailable("The view cannot be read now")
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EndBody {
    token: String,
}

/// The button in the banner. The player is told, as when the admin site ends it.
async fn end_handler(
    Extension(accounts): Extension<AccountRepository>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    payload: Result<Json<EndBody>, JsonRejection>,
) -> Response {
    let Ok(Json(body)) = payload else {
        return bad_request("token is required");
    };
    let claims = platform_auth::validate_token(&AuthConfig::from_env(), &body.token);
    let (view_id, universe_id) = match claims {
        Ok(claims) if is_view(&claims) => (claims.sid, claims.universe_id),
        // The token lasts as long as the view, so nothing is left to end.
        _ => return unauthorized("Unauthorized"),
    };
    let (Some(view_id), Some(universe_id)) = (view_id, universe_id) else {
        return unauthorized("Unauthorized");
    };
    let address = connect_info.map(|ConnectInfo(address)| address.ip().to_string());
    let ended = async {
        let accounts = accounts
            .for_universe(universe_id)
            .await
            .map_err(|cause| format!("{cause:?}"))?
            .ok_or("the universe of the view has no shard")?;
        accounts
            .durable()
            .map_err(|cause| format!("{cause:?}"))?
            .end_staff_view(&view_id, address, accounts.several_shards())
            .await
            .map_err(|cause| cause.to_string())
    };
    match ended.await {
        Ok(_) => success(json!({"active": false})),
        Err(cause) => {
            tracing::error!(%cause, "ending a staff view failed");
            service_unavailable("The view cannot be ended now")
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AdmissionBody {
    /// Method and path of the change, with the name of the service in front.
    route: String,
}

/// Checks and records a change that another service is about to make, exactly
/// as the middleware does it for the routes here.
async fn admission_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(claims): Extension<Claims>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    payload: Result<Json<AdmissionBody>, JsonRejection>,
) -> Response {
    let route = match payload {
        Ok(Json(body)) if (1..=200).contains(&body.route.chars().count()) => body.route,
        _ => return bad_request("route is required"),
    };
    let address = connect_info.map(|ConnectInfo(address)| address.ip().to_string());
    // "bots: POST /api/admin/bots": the bot API is the only one that asks.
    let template = route
        .strip_prefix("bots: ")
        .and_then(|request| request.split_once(' '))
        .and_then(|(method, path)| Some((method, bot_staff_route(method, path)?)))
        .map_or_else(
            || "POST /api/staff-changes".to_string(),
            |(method, template)| format!("bots: {method} {template}"),
        );
    match admit_staff_change(&accounts, &claims, address, &template, &route).await {
        Ok(entry) => success(json!({"admitted": true, "entry": entry})),
        Err(refused) => refused.into_response(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutcomeBody {
    /// The entry that the admission named.
    entry: i64,
    /// The HTTP status of the answer.
    status: u16,
}

/// How a change that was admitted above has ended. Only the first answer for an
/// entry of the same person counts.
async fn outcome_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(claims): Extension<Claims>,
    payload: Result<Json<OutcomeBody>, JsonRejection>,
) -> Response {
    let body = match payload {
        Ok(Json(body)) if (100..=599).contains(&body.status) => body,
        _ => return bad_request("entry and status are required"),
    };
    // Only for the bot API: nobody tells the outcome of the gateway's own routes.
    match record_outcome(&accounts, &claims, body.entry, "bots: ", body.status).await {
        Ok(()) => success(json!({"recorded": true})),
        Err(cause) => {
            tracing::error!(%cause, "the outcome of a staff change was not recorded");
            service_unavailable("The outcome cannot be recorded now")
        }
    }
}

/// The bot API refused this caller. The record is kept here, so it says for
/// which of its routes. Everybody can only report themselves, and the limits of
/// the record hold here too.
async fn refusal_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(claims): Extension<Claims>,
    session: Option<Extension<LiveSession>>,
    payload: Result<Json<AdmissionBody>, JsonRejection>,
) -> Response {
    let known = payload.ok().and_then(|Json(body)| {
        let (method, path) = body.route.strip_prefix("bots: ")?.split_once(' ')?;
        let template = bot_staff_route(method, path)?;
        Some((format!("bots: {method} {template}"), body.route.clone()))
    });
    let Some((template, route)) = known else {
        return bad_request("route is not one of the bot API");
    };
    let code = match session {
        Some(Extension(session)) if session.restricted => "account_restricted",
        _ => "permission_denied",
    };
    let database = match accounts.durable() {
        Ok(database) => database,
        Err(_) => return service_unavailable("Refusals cannot be recorded"),
    };
    database
        .note_refused_caller(&claims, None, &template, &route, code)
        .await;
    success(json!({"received": true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::authorization::ROUTE_AUTHORIZATION;

    #[test]
    fn a_view_only_reads_what_players_read() {
        for path in READABLE {
            assert!(
                ROUTE_AUTHORIZATION.iter().any(|rule| rule.path == *path
                    && rule.method == "GET"
                    && rule.policy == ActorPolicy::Player),
                "{path}"
            );
        }
        for hidden in [
            "messages",
            "chat",
            "notification",
            "invitation",
            "application",
            "shop",
            "payment",
            "privacy",
            "session",
            "factor",
            "block",
            "account/profile",
        ] {
            assert!(
                !READABLE.iter().any(|path| path.contains(hidden)),
                "{hidden}"
            );
        }
    }
}
