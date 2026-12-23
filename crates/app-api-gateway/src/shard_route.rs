//! Sends every request to the shard that holds the caller's universe.
//!
//! Runs after authorization and before handlers. The guard has found the shard
//! from the verified token and has checked the session there; this replaces the
//! `Extension<Option<Database>>` and [`AppState`] a handler receives by those of
//! that shard. Nothing in a header, a query or a body has a say in it.
//!
//! Without a shard a handler gets no database at all, so that a route nobody
//! thought of fails instead of working on some shard. With a single shard there
//! is nothing to choose.
//!
//! Also keeps players out of a universe that is not online (UNI-006), which only
//! the shard knows.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::body::{Body, Bytes, HttpBody};
use axum::extract::{FromRequest, MatchedPath};
use axum::http::{header, Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::RequestExt;
use platform_auth::Claims;
use platform_db::{
    normalize_account_email, AuthActionPurpose, AuthSessionError, Database, Shard, ShardRouter,
};
use serde::Deserialize;
use serde_json::Value;

use crate::accounts::{AccountRepository, ChosenShard};
use crate::auth_guard::{refusal, universe_is_moving, BearerToken};
use crate::response::{not_found, service_unavailable, success, unauthorized, Rejection};
use crate::routes::staff_view::{END_PATH, OPEN_PATH};
use crate::routes::universe::check_universe_is_playable;
use crate::state::AppState;

/// After this time the shard is asked whether it is still there.
const SLOW: Duration = Duration::from_secs(4);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(40);
const MAX_LINK_BODY_BYTES: usize = 64 * 1024;

/// Routes that need no login and no database.
const STATIC_ROUTES: &[&str] = &[
    "/health",
    "/api/health",
    "/ready",
    "/api/themes",
    "/api/themes/:id",
    // These find their shards themselves.
    "/api/appeals",
    "/api/appeals/status",
    "/api/communications/unsubscribe",
    "/api/webhooks/email",
    "/api/webhooks/sms",
    "/api/webhooks/payments/:provider",
    "/assets/planets/:image",
];

/// An `<img>` sends no token, so its address names the universe.
const LOGO_PATH: &str = "/api/alliances/:alliance_id/logo";

pub async fn route_to_shard(mut request: Request<Body>, next: Next<Body>) -> Response {
    let universe = request.extensions().get::<Claims>();
    if let Some(universe_id) = universe.and_then(|claims| claims.universe_id) {
        platform_observability::http::note_universe(universe_id);
    }
    let Some(accounts) = request.extensions().get::<AccountRepository>().cloned() else {
        return next.run(request).await;
    };
    let Some(router) = accounts.several_shards().cloned() else {
        return match refuse_unless_playable(&request).await {
            Ok(()) => next.run(request).await,
            Err(refusal) => refusal.into_response(),
        };
    };
    let path = request
        .extensions()
        .get::<MatchedPath>()
        .map(|path| path.as_str().to_string())
        .unwrap_or_default();

    if path.starts_with("/api/shards/") {
        // The registry of servers is common to all shards.
        use_database(&mut request, Some(router.directory().clone()));
        return next.run(request).await;
    }
    if path == OPEN_PATH || path == END_PATH {
        // Its body names the universe, and the handler finds the shard.
        use_database(&mut request, None);
        return next.run(request).await;
    }
    if path == "/api/universe" && matches!(*request.method(), Method::GET | Method::HEAD) {
        return all_universes(&router, &accounts, &request, next).await;
    }
    if path == "/api/universe/:id" && matches!(*request.method(), Method::GET | Method::HEAD) {
        return match universe_in_path(&accounts, request.uri().path()).await {
            Ok(accounts) => run_on_shard(accounts, request, next, false).await,
            Err(refusal) => refusal.into_response(),
        };
    }

    if path == LOGO_PATH {
        // The number of an alliance alone could be one of several shards.
        let place = universe_in_query(&accounts, request.uri().query()).await;
        return match place {
            Ok(accounts) => run_on_shard(accounts, request, next, false).await,
            Err(refusal) => refusal.into_response(),
        };
    }

    // A public route: a player who is signed in sees their own shard.
    let guarded = request.extensions().get::<Claims>().is_some();
    if !guarded
        && !path.starts_with("/api/auth/")
        && request.headers().contains_key(header::AUTHORIZATION)
    {
        match request.extract_parts::<BearerToken>().await {
            Ok(_) => {}
            Err(refusal) if refusal.status() == StatusCode::UNAUTHORIZED => {}
            Err(refusal) => return refusal,
        }
    }
    let accounts = request
        .extensions()
        .get::<AccountRepository>()
        .cloned()
        .unwrap_or(accounts);
    if accounts.shard().is_some() {
        return run_on_shard(accounts, request, next, guarded).await;
    }
    use_database(&mut request, None);
    if request.extensions().get::<Claims>().is_some() {
        return refusal(
            StatusCode::BAD_REQUEST,
            "universe_required",
            "The token must name the universe it is for",
        );
    }
    if path.starts_with("/api/auth/") {
        return sign_in_route(&path, &router, accounts, request, next).await;
    }
    if path.is_empty() || STATIC_ROUTES.contains(&path.as_str()) {
        return next.run(request).await;
    }
    unauthorized("Unauthorized")
}

/// `guarded` routes are those a player must be signed in for. The others only
/// show something and stay open during maintenance.
async fn run_on_shard(
    accounts: AccountRepository,
    mut request: Request<Body>,
    next: Next<Body>,
    guarded: bool,
) -> Response {
    let Some(shard) = accounts.shard().cloned() else {
        return service_unavailable("Account service is unavailable");
    };
    use_database(&mut request, Some(shard.database().clone()));
    if !accounts.is_first_shard() {
        let state = request
            .extensions()
            .get::<AppState>()
            .map(|state| state.for_shard(shard.shard_id()));
        if let Some(state) = state {
            request.extensions_mut().insert(state);
        }
    }
    request.extensions_mut().insert(accounts);
    let chosen = Arc::new(OnceLock::from(shard));
    let work = async {
        if guarded {
            if let Err(refusal) = refuse_unless_playable(&request).await {
                return refusal.into_response();
            }
        }
        next.run(request).await
    };
    watched(chosen, work).await
}

/// Asks the database that the handler is going to use.
async fn refuse_unless_playable(request: &Request<Body>) -> Result<(), Rejection> {
    let extensions = request.extensions();
    let (Some(claims), Some(Some(database))) = (
        extensions.get::<Claims>(),
        extensions.get::<Option<Database>>(),
    ) else {
        return Ok(());
    };
    let path = request.uri().path();
    // The account itself, as under /api/auth/.
    if path == "/api/users/me" {
        return Ok(());
    }
    check_universe_is_playable(database, &claims.role, claims.universe_id, path).await
}

/// Runs a request, and ends it when its shard turns out to be stopped. Without
/// this, requests to a shard that hangs would pile up.
async fn watched(
    chosen: ChosenShard,
    work: impl std::future::Future<Output = Response>,
) -> Response {
    let watch = async {
        let started = tokio::time::Instant::now();
        while started.elapsed() < REQUEST_TIMEOUT {
            tokio::time::sleep(SLOW).await;
            if let Some(shard) = chosen.get() {
                shard.suspect().await;
                if shard.is_down() {
                    break;
                }
            }
        }
    };
    let response = tokio::select! {
        response = work => response,
        () = watch => return service_unavailable("This universe is unavailable, try again later"),
    };
    if response.status().is_server_error() && response.status() != StatusCode::NOT_IMPLEMENTED {
        if let Some(shard) = chosen.get() {
            shard.suspect().await;
        }
    }
    response
}

fn use_database(request: &mut Request<Body>, database: Option<Database>) {
    request
        .extensions_mut()
        .insert::<Option<Database>>(database);
}

// ----- Universes -----------------------------------------------------------

/// Asks every shard with the same handler and joins the lists. Universes of a
/// stopped shard are left out.
async fn all_universes(
    router: &ShardRouter,
    accounts: &AccountRepository,
    request: &Request<Body>,
    next: Next<Body>,
) -> Response {
    let mut answers = Vec::new();
    for shard in router.shards() {
        let mut copy = Request::new(Body::empty());
        *copy.method_mut() = Method::GET;
        *copy.uri_mut() = request.uri().clone();
        *copy.headers_mut() = request.headers().clone();
        if let Some(state) = request.extensions().get::<AppState>() {
            copy.extensions_mut().insert(state.clone());
        }
        let (accounts, next, shard) = (
            accounts.on_shard(shard.clone()),
            next.clone(),
            shard.clone(),
        );
        answers.push(tokio::spawn(async move {
            shard.admit().await.ok()?;
            let response = run_on_shard(accounts, copy, next, false).await;
            if response.status() != StatusCode::OK {
                return None;
            }
            let body: Value = serde_json::from_slice(&whole_body(response).await?).ok()?;
            Some((shard, body.get("data")?.as_array()?.clone()))
        }));
    }
    let mut universes = Vec::new();
    let mut answered = false;
    for answer in answers {
        let Ok(Some((shard, entries))) = answer.await else {
            continue;
        };
        answered = true;
        for entry in entries {
            if placed_on(router, &shard, &entry).await {
                universes.push(entry);
            }
        }
    }
    if !answered {
        return service_unavailable("The list of universes is unavailable");
    }
    success(universes)
}

/// Whether players would be sent to this shard for the universe.
async fn placed_on(router: &ShardRouter, shard: &Arc<Shard>, universe: &Value) -> bool {
    let Some(id) = universe.get("id").and_then(Value::as_i64) else {
        return false;
    };
    matches!(
        router.shard_of_universe(id).await,
        Ok(Some(place)) if place.shard_id() == shard.shard_id()
    )
}

async fn whole_body(response: Response) -> Option<Vec<u8>> {
    let mut body = response.into_body();
    let mut bytes = Vec::new();
    while let Some(chunk) = body.data().await {
        bytes.extend_from_slice(&chunk.ok()?);
    }
    Some(bytes)
}

/// Everybody may see a universe, so its id may come from the path.
async fn universe_in_path(
    accounts: &AccountRepository,
    path: &str,
) -> Result<AccountRepository, Rejection> {
    let id = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .and_then(|id| id.parse::<i64>().ok());
    on_shard_of(accounts, id).await
}

async fn universe_in_query(
    accounts: &AccountRepository,
    query: Option<&str>,
) -> Result<AccountRepository, Rejection> {
    let id = query
        .into_iter()
        .flat_map(|query| query.split('&'))
        .find_map(|pair| pair.strip_prefix("universe="))
        .and_then(|id| id.parse::<i64>().ok());
    on_shard_of(accounts, id).await
}

async fn on_shard_of(
    accounts: &AccountRepository,
    id: Option<i64>,
) -> Result<AccountRepository, Rejection> {
    let place = match id {
        Some(id) => accounts.for_universe(id).await,
        None => Ok(None),
    };
    place
        .map_err(|error| {
            tracing::warn!(?error, "universe unavailable");
            universe_is_moving(&format!("{error:?}")).unwrap_or_else(|| {
                service_unavailable("This universe is unavailable, try again later")
            })
        })?
        .ok_or_else(|| not_found("Universe not found").into())
}

// ----- Before signing in ---------------------------------------------------

#[derive(Deserialize)]
struct Recovery {
    email: String,
}

#[derive(Deserialize)]
struct Link {
    token: String,
}

/// Login, registration and refresh find the shard themselves. The routes for a
/// forgotten password and for emailed links work on one shard, which is found
/// here from the address or the secret in the link.
async fn sign_in_route(
    path: &str,
    router: &ShardRouter,
    accounts: AccountRepository,
    mut request: Request<Body>,
    next: Next<Body>,
) -> Response {
    let chosen = ChosenShard::default();
    let accounts = accounts.watched_by(chosen.clone());
    let purpose = match path {
        "/api/auth/password/forgot" => None,
        "/api/auth/password/reset" => Some(AuthActionPurpose::PasswordReset),
        "/api/auth/email/verify" => Some(AuthActionPurpose::EmailVerification),
        "/api/auth/email/confirm" => Some(AuthActionPurpose::EmailChange),
        "/api/auth/email/undo" => Some(AuthActionPurpose::EmailChangeUndo),
        _ => {
            request.extensions_mut().insert(accounts);
            return watched(chosen, next.run(request)).await;
        }
    };
    let changes_email = matches!(
        purpose,
        Some(AuthActionPurpose::EmailChange | AuthActionPurpose::EmailChangeUndo)
    );
    let (mut request, body) = match buffered(request).await {
        Ok(buffered) => buffered,
        Err(refusal) => return refusal.into_response(),
    };
    let work = async {
        let found = match purpose {
            None => match serde_json::from_slice::<Recovery>(&body) {
                Ok(input) => {
                    accounts
                        .for_email(&normalize_account_email(&input.email))
                        .await
                }
                // The handler explains what is wrong with the input.
                Err(_) => Ok(accounts),
            },
            Some(purpose) => match serde_json::from_slice::<Link>(&body) {
                Ok(input) => link_owner(router, &accounts, purpose, &input.token).await,
                Err(_) => Ok(accounts),
            },
        };
        let accounts = match found {
            Ok(accounts) => accounts,
            Err(AuthSessionError::InvalidToken) => {
                return refusal(
                    StatusCode::BAD_REQUEST,
                    "link_invalid",
                    "This link is not valid any more. Ask for a new one.",
                )
            }
            Err(error) => {
                tracing::warn!(?error, "the shard of a request could not be found");
                return universe_is_moving(&format!("{error:?}"))
                    .unwrap_or_else(|| service_unavailable("Account service is unavailable"));
            }
        };
        let shard = accounts.shard().cloned();
        request.extensions_mut().insert(accounts);
        let response = next.run(request).await;
        if let (true, true, Some(shard)) = (changes_email, response.status().is_success(), shard) {
            // Now rather than within seconds: the next login uses the address.
            if let Err(error) = router.sync_shard(&shard).await {
                tracing::warn!(%error, "directory not updated yet after a change of address");
            }
        }
        response
    };
    watched(chosen.clone(), work).await
}

/// The repository that issued a link. If the link gives the account another
/// address, that address is held for it on all shards first. An address that
/// somebody else has makes the link unusable, as on a single shard.
async fn link_owner(
    router: &ShardRouter,
    accounts: &AccountRepository,
    purpose: AuthActionPurpose,
    token: &str,
) -> Result<AccountRepository, AuthSessionError> {
    let digest = platform_auth::refresh_token_digest(token);
    let accounts = accounts.for_link(purpose, &digest).await?;
    if matches!(
        purpose,
        AuthActionPurpose::EmailChange | AuthActionPurpose::EmailChangeUndo
    ) {
        let database = accounts.durable()?;
        if database.auth_action_token_is_open(purpose, &digest).await? {
            if let Some(subject) = database.auth_action_token_subject(purpose, &digest).await? {
                let held = router
                    .claim_email(subject.universe_id, subject.user_id, &subject.target_email)
                    .await
                    .map_err(|error| AuthSessionError::Database(error.to_string()))?;
                if !held {
                    return Err(AuthSessionError::InvalidToken);
                }
            }
        }
    }
    Ok(accounts)
}

/// The request with its body read, and a copy of the body.
async fn buffered(request: Request<Body>) -> Result<(Request<Body>, Bytes), Rejection> {
    let (parts, body) = request.into_parts();
    let body = Bytes::from_request(Request::new(body), &())
        .await
        .map_err(IntoResponse::into_response)?;
    if body.len() > MAX_LINK_BODY_BYTES {
        return Err(StatusCode::PAYLOAD_TOO_LARGE.into_response().into());
    }
    Ok((Request::from_parts(parts, Body::from(body.clone())), body))
}
