//! A verified login may create a fresh player in a published seasonal universe.
//! Entering issues an ordinary player session, never credentials for the owner.
use super::{
    auth,
    leaderboard::{player, unavailable},
};
use crate::accounts::AccountRepository;
use crate::auth_guard::{refusal, require_recent_proof, AuthenticatedClaims};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, success, Rejection};
use axum::{
    extract::ConnectInfo,
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get, post},
    Extension, Json, Router,
};
use platform_auth::LiveSession;
use platform_db::{AccountCreateError, Database, RegistrationDetails};
use serde::Deserialize;
use serde_json::json;
use std::net::SocketAddr;

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/achievements/worlds", ActorPolicy::Player),
    rule!("POST", "/api/achievements/worlds/join", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/achievements/worlds/enter",
        ActorPolicy::Player
    ),
];
pub fn router() -> Router {
    Router::new()
        .route("/api/achievements/worlds", get(worlds))
        .route("/api/achievements/worlds/join", post(join))
        .route("/api/achievements/worlds/enter", post(enter))
}

fn denied() -> Rejection {
    refusal(
        StatusCode::CONFLICT,
        "season_unavailable",
        "Season entry is unavailable. Check registration, invitation and approval.",
    )
    .into()
}

async fn worlds(
    AuthenticatedClaims(claims): AuthenticatedClaims,
    Extension(accounts): Extension<AccountRepository>,
    Extension(db): Extension<Option<Database>>,
) -> Result<Response, Rejection> {
    let (db, id, _) = player(&claims.sub, db).await?;
    let mut list = if accounts.several_shards().is_some() {
        json!({"worlds":[], "eligible":false, "isSeasonPlayer":false})
    } else {
        db.season_worlds(id)
            .await
            .map_err(|e| unavailable("season worlds", &e))?
    };
    list["terms"] = json!(auth::terms_settings()?);
    list["transfersEnabled"] = json!(db
        .prize_transfers_enabled(id)
        .await
        .map_err(|e| unavailable("prize policy", &e))?);
    Ok(success(list))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Join {
    universe_id: i64,
    season_id: i32,
    username: String,
    invitation_token: Option<String>,
    terms: crate::terms::TermsAnswer,
}
async fn join(
    AuthenticatedClaims(claims): AuthenticatedClaims,
    Extension(accounts): Extension<AccountRepository>,
    Extension(db): Extension<Option<Database>>,
    session: Option<Extension<LiveSession>>,
    client: Option<ConnectInfo<SocketAddr>>,
    Json(input): Json<Join>,
) -> Result<Response, Rejection> {
    require_recent_proof(session.as_deref())?;
    if accounts.several_shards().is_some()
        || session
            .as_deref()
            .is_none_or(|s| s.seasonal || s.staff_site)
    {
        return Err(denied());
    }
    let name = input.username.trim();
    if !auth::valid_username(name) || platform_db::reserved_player_name(name) {
        return Err(bad_request("Choose a valid player name.").into());
    }
    let terms = auth::terms_settings()?.confirm(&input.terms)?;
    let (db, id, _) = player(&claims.sub, db).await?;
    let security = auth::session_security()?;
    let digest = security.digest_registration_ip(auth::client_block(client.as_ref()).as_deref());
    let status = accounts
        .admit_auth_registration(&digest, security.registration_throttle_policy)
        .await
        .map_err(auth::session_repository_error)?;
    if status.blocked {
        return Err(auth::registration_rate_limited(status.retry_after_seconds).into());
    }
    let details = RegistrationDetails {
        accepted_terms: Some(terms),
        invitation_hash: input
            .invitation_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| platform_auth::refresh_token_digest(s).to_vec()),
        provider: None,
    };
    match db
        .join_season_world(id, input.universe_id, input.season_id, name, &details)
        .await
    {
        Ok(()) => Ok(success(json!({"joined":true}))),
        Err(AccountCreateError::Duplicate) => Err(refusal(
            StatusCode::CONFLICT,
            "season_duplicate",
            "Already registered or player name unavailable.",
        )
        .into()),
        Err(AccountCreateError::Database(e)) => Err(unavailable("season signup", &e)),
        Err(_) => Err(denied()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Enter {
    universe_id: i64,
}
async fn enter(
    AuthenticatedClaims(claims): AuthenticatedClaims,
    Extension(accounts): Extension<AccountRepository>,
    Extension(db): Extension<Option<Database>>,
    session: Option<Extension<LiveSession>>,
    client: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Json(input): Json<Enter>,
) -> Result<Response, Rejection> {
    require_recent_proof(session.as_deref())?;
    let session = session.as_deref().ok_or_else(denied)?;
    if session.seasonal || session.staff_site || accounts.several_shards().is_some() {
        return Err(denied());
    }
    let sid = claims.sid.as_deref().ok_or_else(denied)?;
    let (db, id, _) = player(&claims.sub, db).await?;
    let character = db
        .season_character(id, input.universe_id)
        .await
        .map_err(|e| unavailable("season player", &e))?
        .ok_or_else(denied)?;
    let security = auth::session_security()?;
    let mut origin = auth::SessionOrigin::new(
        &security,
        auth::client_block(client.as_ref()).as_deref(),
        &headers,
        &character,
    );
    origin.season_owner = Some((id, claims.auth_epoch));
    origin.season_session_id = Some(sid.to_string());
    let response = auth::create_session_payload(&accounts, &character, &security, origin).await;
    if response
        .headers()
        .contains_key(platform_auth::ACCESS_TOKEN_HEADER)
    {
        accounts
            .revoke_auth_session(&claims.sub, sid)
            .await
            .map_err(auth::session_repository_error)?;
    }
    Ok(response)
}
