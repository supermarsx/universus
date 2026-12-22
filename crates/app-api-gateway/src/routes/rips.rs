use axum::response::Response;
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;

use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, not_implemented};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DestroyMoonRequest {
    source_moon_id: Option<i64>,
    target_moon_id: Option<i64>,
    num_deathstars: Option<i32>,
    speed_percent: Option<f64>,
}

pub const POLICIES: &[RouteAuthorization] =
    &[rule!("POST", "/api/rips/destroyMoon", ActorPolicy::Player)];

pub fn router() -> Router {
    Router::new().route("/api/rips/destroyMoon", post(destroy_moon_handler))
}

async fn destroy_moon_handler(Json(payload): Json<DestroyMoonRequest>) -> Response {
    let source_moon_id = payload.source_moon_id.unwrap_or(0);
    let target_moon_id = payload.target_moon_id.unwrap_or(0);
    let num_deathstars = payload.num_deathstars.unwrap_or(0);
    let speed_percent = payload.speed_percent.unwrap_or(100.0);

    if source_moon_id <= 0
        || target_moon_id <= 0
        || source_moon_id == target_moon_id
        || !(1..=10_000).contains(&num_deathstars)
        || !speed_percent.is_finite()
        || !(10.0..=100.0).contains(&speed_percent)
    {
        return bad_request("Invalid destroy moon request");
    }

    not_implemented("Destroying a moon is not available yet")
}
