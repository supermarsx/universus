//! A short-lived proof in an HttpOnly cookie bridges two separate logins.
//! The proof never enters an API URL, browser script or invitation code.
use super::leaderboard::{player, unavailable};
use crate::auth_guard::{refusal, require_recent_proof, AuthUser};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{success, Rejection};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_auth::LiveSession;
use platform_db::Database;
use serde::Deserialize;
use serde_json::json;

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/achievements/prizes", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/achievements/prizes/prepare",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/achievements/prizes/transfer",
        ActorPolicy::Player
    ),
];
pub fn router() -> Router {
    Router::new()
        .route("/api/achievements/prizes", get(prizes))
        .route("/api/achievements/prizes/prepare", post(prepare))
        .route("/api/achievements/prizes/transfer", post(transfer))
}

const PROOF: &str = "x-universus-prize-proof";
type Db = Extension<Option<Database>>;

fn proof(headers: &HeaderMap) -> Option<(i32, &str)> {
    let (id, secret) = headers.get(PROOF)?.to_str().ok()?.split_once('.')?;
    Some((id.parse().ok()?, secret))
}

fn invalid() -> Rejection {
    refusal(
        StatusCode::CONFLICT,
        "prize_invalid",
        "Verify both accounts and prepare the destination again.",
    )
    .into()
}

async fn prizes(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    headers: HeaderMap,
) -> Result<Response, Rejection> {
    let (db, id, _) = player(&user.user_id, db).await?;
    if !db
        .prize_transfers_enabled(id)
        .await
        .map_err(|e| unavailable("prize policy", &e))?
    {
        return Ok(success(
            json!({"enabled":false, "destination":null, "prizes":[]}),
        ));
    }
    let destination = match proof(&headers) {
        Some((target, secret)) => db
            .prize_destination(id, target, secret)
            .await
            .map_err(|e| unavailable("prize destination", &e))?,
        None => None,
    };
    let prizes = db
        .transferable_prizes(id)
        .await
        .map_err(|e| unavailable("prizes", &e))?;
    Ok(success(
        json!({"enabled":true,"destination":destination,"prizes":prizes}),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Prepare {
    winner_name: String,
}

async fn prepare(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    session: Option<Extension<LiveSession>>,
    Json(input): Json<Prepare>,
) -> Result<Response, Rejection> {
    require_recent_proof(session.as_deref())?;
    if input.winner_name.trim().is_empty() || input.winner_name.len() > 200 {
        return Err(invalid());
    }
    let (db, id, _) = player(&user.user_id, db).await?;
    let secret = platform_auth::generate_opaque_refresh_token();
    if !db
        .prepare_prize_destination(id, input.winner_name.trim(), &secret)
        .await
        .map_err(|e| unavailable("prepare prize", &e))?
    {
        return Err(invalid());
    }
    let mut response = success(json!({"expiresInSeconds":600}));
    response.headers_mut().insert(
        PROOF,
        format!("{id}.{secret}").parse().expect("opaque secret"),
    );
    Ok(response)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Transfer {
    season_id: i32,
    destination_id: i32,
}

async fn transfer(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    session: Option<Extension<LiveSession>>,
    headers: HeaderMap,
    Json(input): Json<Transfer>,
) -> Result<Response, Rejection> {
    require_recent_proof(session.as_deref())?;
    let (target, secret) = proof(&headers)
        .filter(|(id, _)| *id == input.destination_id)
        .ok_or_else(invalid)?;
    let (db, id, _) = player(&user.user_id, db).await?;
    match db
        .transfer_season_prize(id, target, secret, input.season_id)
        .await
        .map_err(|e| unavailable("transfer prize", &e))?
    {
        Ok(()) => {
            let mut response = success(json!({"transferred":true}));
            response
                .headers_mut()
                .insert(PROOF, axum::http::HeaderValue::from_static(""));
            Ok(response)
        }
        Err("balance") => Err(refusal(
            StatusCode::CONFLICT,
            "prize_balance",
            "The full prize balance is required.",
        )
        .into()),
        Err("cosmetic") => Err(refusal(
            StatusCode::CONFLICT,
            "prize_cosmetic",
            "The cosmetic is unavailable or already owned.",
        )
        .into()),
        Err(_) => Err(invalid()),
    }
}
