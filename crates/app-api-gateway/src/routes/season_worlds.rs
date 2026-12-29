//! One authenticated identity can own a separate player in each universe.
use super::{
    auth,
    leaderboard::{player, unavailable},
};
use crate::accounts::AccountRepository;
use crate::auth_guard::{refusal, require_recent_proof, AuthenticatedClaims};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, success, Rejection};
use axum::{
    extract::{ConnectInfo, MatchedPath},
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
    rule!("GET", "/api/lobby", ActorPolicy::Player),
    rule!("POST", "/api/lobby/join", ActorPolicy::Player),
    rule!("POST", "/api/lobby/enter", ActorPolicy::Player),
    rule!("POST", "/api/lobby/preference", ActorPolicy::Player),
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
        .route("/api/lobby", get(lobby))
        .route("/api/lobby/join", post(join))
        .route("/api/lobby/enter", post(enter))
        .route("/api/lobby/preference", post(preference))
        .route("/api/achievements/worlds", get(worlds))
        .route("/api/achievements/worlds/join", post(join))
        .route("/api/achievements/worlds/enter", post(enter))
}

fn denied() -> Rejection {
    refusal(
        StatusCode::CONFLICT,
        "season_unavailable",
        "Universe entry is unavailable. Check registration, invitation and approval.",
    )
    .into()
}

async fn lobby(
    AuthenticatedClaims(claims): AuthenticatedClaims,
    Extension(accounts): Extension<AccountRepository>,
    Extension(db): Extension<Option<Database>>,
    session: Option<Extension<LiveSession>>,
) -> Result<Response, Rejection> {
    let live = session
        .as_deref()
        .filter(|s| !s.staff_site)
        .ok_or_else(denied)?;
    let (db, current, _) = player(&claims.sub, db).await?;
    let owner = if live.seasonal {
        let (primary, _) = db
            .linked_session_owner(&claims.sub, claims.sid.as_deref().ok_or_else(denied)?)
            .await
            .map_err(|e| unavailable("lobby owner", &e))?
            .ok_or_else(denied)?;
        primary.id.parse::<i32>().map_err(|_| denied())?
    } else {
        current
    };
    let mut list = db
        .lobby_worlds(owner, current)
        .await
        .map_err(|e| unavailable("lobby", &e))?;
    if accounts.several_shards().is_some() {
        // Character creation cannot cross independent identity directories.
        list["eligible"] = json!(false);
        if let Some(rows) = list["worlds"].as_array_mut() {
            for row in rows {
                row["canJoin"] = json!(false);
            }
        }
    }
    list["preferredUniverseId"] = json!(db
        .lobby_destination(&owner.to_string())
        .await
        .map_err(|e| unavailable("lobby preference", &e))?
        .flatten());
    list["terms"] = json!(auth::terms_settings()?);
    Ok(success(list))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Preference {
    universe_id: serde_json::Value,
}

async fn preference(
    AuthenticatedClaims(claims): AuthenticatedClaims,
    Extension(db): Extension<Option<Database>>,
    session: Option<Extension<LiveSession>>,
    Json(input): Json<Preference>,
) -> Result<Response, Rejection> {
    if session.as_deref().is_none_or(|s| s.staff_site) {
        return Err(denied());
    }
    let world = if input.universe_id.is_null() {
        None
    } else {
        Some(
            input
                .universe_id
                .as_i64()
                .filter(|id| *id > 0)
                .ok_or_else(denied)?,
        )
    };
    let (db, _, _) = player(&claims.sub, db).await?;
    let (owner, _) = db
        .linked_session_owner(&claims.sub, claims.sid.as_deref().ok_or_else(denied)?)
        .await
        .map_err(|e| unavailable("lobby owner", &e))?
        .ok_or_else(denied)?;
    let id = owner.id.parse::<i32>().map_err(|_| denied())?;
    if !db
        .set_lobby_destination(id, world)
        .await
        .map_err(|e| unavailable("lobby preference", &e))?
    {
        return Err(denied());
    }
    Ok(success(json!({"preferredUniverseId":world})))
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
    path: MatchedPath,
    AuthenticatedClaims(claims): AuthenticatedClaims,
    Extension(accounts): Extension<AccountRepository>,
    Extension(db): Extension<Option<Database>>,
    session: Option<Extension<LiveSession>>,
    client: Option<ConnectInfo<SocketAddr>>,
    Json(input): Json<Join>,
) -> Result<Response, Rejection> {
    require_recent_proof(session.as_deref())?;
    let general = path.as_str() == "/api/lobby/join";
    if accounts.durable().is_err()
        || accounts.several_shards().is_some()
        || (!general && input.season_id <= 0)
        || session
            .as_deref()
            .is_none_or(|s| s.staff_site || (s.seasonal && !general))
    {
        return Err(denied());
    }
    let name = input.username.trim();
    if !auth::valid_username(name) || platform_db::reserved_player_name(name) {
        return Err(bad_request("Choose a valid player name.").into());
    }
    let terms = auth::terms_settings()?.confirm(&input.terms)?;
    let (db, mut id, _) = player(&claims.sub, db).await?;
    if general {
        let (owner, _) = db
            .linked_session_owner(&claims.sub, claims.sid.as_deref().ok_or_else(denied)?)
            .await
            .map_err(|e| unavailable("lobby owner", &e))?
            .ok_or_else(denied)?;
        id = owner.id.parse().map_err(|_| denied())?;
    }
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
    path: MatchedPath,
    AuthenticatedClaims(claims): AuthenticatedClaims,
    Extension(accounts): Extension<AccountRepository>,
    session: Option<Extension<LiveSession>>,
    client: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Json(input): Json<Enter>,
) -> Result<Response, Rejection> {
    let general = path.as_str() == "/api/lobby/enter";
    if !general {
        require_recent_proof(session.as_deref())?;
    }
    let session = session.as_deref().ok_or_else(denied)?;
    if session.staff_site || (!general && session.seasonal) || accounts.several_shards().is_some() {
        return Err(denied());
    }
    let sid = claims.sid.as_deref().ok_or_else(denied)?;
    let (db, _, current) = player(&claims.sub, accounts.durable().ok().cloned()).await?;
    if current == input.universe_id {
        return Err(denied());
    }
    let (primary, epoch) = db
        .linked_session_owner(&claims.sub, sid)
        .await
        .map_err(|e| unavailable("lobby owner", &e))?
        .ok_or_else(denied)?;
    let owner = primary.id.parse::<i32>().map_err(|_| denied())?;
    let character = if general && primary.universe_id == Some(input.universe_id) {
        if db
            .universe_play_access(input.universe_id)
            .await
            .map_err(|e| unavailable("lobby access", &e))?
            != platform_db::UniversePlayAccess::Open
        {
            return Err(denied());
        }
        primary
    } else {
        db.season_character(owner, input.universe_id)
            .await
            .map_err(|e| unavailable("linked player", &e))?
            .ok_or_else(denied)?
    };
    let security = auth::session_security()?;
    let mut origin = auth::SessionOrigin::new(
        &security,
        auth::client_block(client.as_ref()).as_deref(),
        &headers,
        &character,
    );
    origin.season_owner = Some((owner, epoch));
    origin.season_session_id = Some(sid.to_string());
    origin.linked_switch = general;
    Ok(auth::create_session_payload(&accounts, &character, &security, origin).await)
}
