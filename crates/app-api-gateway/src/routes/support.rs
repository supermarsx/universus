//! Players can only submit and retrieve their own private requests.
use super::shop::player;
use crate::auth_guard::{refusal, AuthUser};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, service_unavailable, success, Rejection};
use axum::{
    extract::rejection::JsonRejection, http::StatusCode, response::Response, routing::get,
    Extension, Json, Router,
};
use platform_db::{Database, StaffError, SupportInput};
use serde_json::json;

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/support/handovers", ActorPolicy::Player),
    rule!("POST", "/api/support/handovers", ActorPolicy::Player),
    rule!("GET", "/api/support/cases", ActorPolicy::Player),
    rule!("POST", "/api/support/cases", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/support/cases", get(list).post(create))
        .route(
            "/api/support/handovers",
            get(handovers).post(handover_action),
        )
}

fn unavailable() -> Response {
    service_unavailable("Support is unavailable")
}

async fn handovers(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
) -> Result<Response, Rejection> {
    Ok(success(
        db.ok_or_else(unavailable)?
            .handover_reviews(player(&user)?)
            .await
            .map_err(|_| unavailable())?,
    ))
}

async fn handover_action(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    session: Option<Extension<platform_auth::LiveSession>>,
    body: Result<Json<platform_db::HandoverAction>, JsonRejection>,
) -> Result<Response, Rejection> {
    let Json(action) = body.map_err(|_| bad_request("Invalid support request"))?;
    crate::auth_guard::require_recent_proof(session.as_deref())?;
    let result = db
        .ok_or_else(unavailable)?
        .handover_action(player(&user)?, action)
        .await
        .map_err(|error| match error {
            StaffError::Conflict(_) => refusal(
                StatusCode::CONFLICT,
                "handover_unavailable",
                "Handover review unavailable",
            ),
            _ => unavailable(),
        })?;
    Ok(success(result))
}

async fn list(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
) -> Result<Response, Rejection> {
    let rows = db
        .ok_or_else(unavailable)?
        .support_cases(player(&user)?)
        .await
        .map_err(|_| unavailable())?;
    Ok(success(json!({"cases":rows})))
}

async fn create(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    body: Result<Json<SupportInput>, JsonRejection>,
) -> Result<Response, Rejection> {
    let Json(input) = body.map_err(|_| bad_request("Invalid support request"))?;
    let case = db
        .ok_or_else(unavailable)?
        .submit_support_case(player(&user)?, input)
        .await
        .map_err(|err| match err {
            StaffError::Invalid(_) | StaffError::NotFound => bad_request("Invalid support request"),
            StaffError::Conflict("too_many_attempts") => refusal(
                StatusCode::TOO_MANY_REQUESTS,
                "too_many_attempts",
                "Please wait before submitting another request",
            ),
            _ => unavailable(),
        })?;
    Ok(success(json!({"case":case})))
}
