//! Ads on the player's pages, and the consent for those of third parties
//! (ADS-004 to ADS-012).
//!
//! The site asks for `/api/ads/page` while it writes a page, and opens the
//! content security policy only for the hosts in the answer. The browser asks
//! for the ad itself when its place comes into view.

use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use platform_db::{AdConsentState, AdContent, AdError, Database, AD_LANGUAGES, AD_PLACEMENTS};
use serde::Deserialize;
use serde_json::{json, Value};

use super::shop::player;
use crate::auth_guard::{refusal, AuthUser};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, not_found, service_unavailable, success, Rejection};

const UNAVAILABLE: &str = "Ads are unavailable";

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/ads/page", ActorPolicy::Player),
    rule!("POST", "/api/ads/slots", ActorPolicy::Player),
    rule!("POST", "/api/ads/clicks", ActorPolicy::Player),
    rule!("GET", "/api/ads/images/:id", ActorPolicy::Player),
    // Below /api/privacy/, so that a consent can always be withdrawn, also by
    // a restricted account and during maintenance.
    rule!("GET", "/api/privacy/advertising", ActorPolicy::Player),
    rule!("PUT", "/api/privacy/advertising", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/ads/page", get(page_handler))
        .route("/api/ads/slots", post(slot_handler))
        .route("/api/ads/clicks", post(click_handler))
        .route("/api/ads/images/:id", get(image_handler))
        .route("/api/privacy/advertising", get(consent_handler))
        .route("/api/privacy/advertising", put(answer_handler))
}

type Handled = Result<Response, Rejection>;

fn connected(database: Option<Database>) -> Result<Database, Rejection> {
    database.ok_or_else(|| service_unavailable(UNAVAILABLE).into())
}

fn failed(error: AdError) -> Rejection {
    match error {
        AdError::Invalid(what) => bad_request(&format!("Invalid {what}")),
        AdError::ConsentChanged => refusal(
            StatusCode::CONFLICT,
            "consent_changed",
            "The question has changed. Read it again",
        ),
        AdError::Database(error) => {
            tracing::error!(%error, "a request for ads failed");
            service_unavailable(UNAVAILABLE)
        }
    }
    .into()
}

fn known_language(language: &str) -> Result<(), Rejection> {
    if AD_LANGUAGES.contains(&language) {
        Ok(())
    } else {
        Err(bad_request("Unknown language").into())
    }
}

#[derive(Deserialize)]
struct PageQuery {
    page: String,
    language: String,
}

async fn page_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Handled {
    let Query(query) = query.map_err(|_| bad_request("page and language are required"))?;
    known_language(&query.language)?;
    let found = connected(database)?
        .ads_on_page(player(&user)?, &query.page, &query.language)
        .await
        .map_err(failed)?;
    Ok(success(json!({
        "placements": found.placements,
        "frameHosts": found.frame_hosts,
        "question": found.question.map(|question| json!({
            "version": question.version,
            "adultAge": question.adult_age,
            "networks": question.networks,
        })),
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Slot {
    page: String,
    placement: String,
    language: String,
}

async fn slot_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    body: Result<Json<Slot>, JsonRejection>,
) -> Handled {
    let Json(slot) = body.map_err(|_| bad_request("page, placement and language are required"))?;
    known_language(&slot.language)?;
    let shown = connected(database)?
        .show_ad(player(&user)?, &slot.page, &slot.placement, &slot.language)
        .await
        .map_err(failed)?;
    let Some(shown) = shown else {
        return Ok(success(Value::Null));
    };
    Ok(success(match shown.content {
        AdContent::House(house) => json!({
            "view": shown.view.map(|view| view.to_string()),
            "campaign": shown.campaign_id,
            "kind": "house",
            "language": house.language,
            "title": house.title,
            "body": house.body,
            "action": house.action,
            "linkUrl": house.link_url,
            "image": house.image_id.map(|id| format!("/api/ads/images/{id}")),
            "imageText": house.image_text,
        }),
        AdContent::Network(network) => json!({
            "campaign": shown.campaign_id,
            "kind": "network",
            "network": network.name,
            "frameUrl": network.frame_url,
        }),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Click {
    campaign: i32,
    placement: String,
    /// From the answer that brought the ad. A click without it never counts.
    #[serde(default)]
    view: Option<String>,
}

/// The answer never says whether the click counted: that is no matter of the
/// player, and whoever tries to add clicks learns nothing.
async fn click_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    body: Result<Json<Click>, JsonRejection>,
) -> Handled {
    let Json(click) = body.map_err(|_| bad_request("campaign and placement are required"))?;
    if !AD_PLACEMENTS.contains(&click.placement.as_str()) {
        return Err(bad_request("Unknown placement").into());
    }
    connected(database)?
        .count_ad_click(
            player(&user)?,
            click.campaign,
            &click.placement,
            click.view.and_then(|view| view.parse().ok()),
        )
        .await
        .map_err(failed)?;
    Ok(success(Value::Null))
}

async fn image_handler(
    AuthUser(_): AuthUser,
    Extension(database): Extension<Option<Database>>,
    Path(id): Path<i32>,
) -> Handled {
    let (content_type, content) = connected(database)?
        .ad_image_for_players(id)
        .await
        .map_err(failed)?
        .ok_or_else(|| not_found("Unknown image"))?;
    Ok((
        [
            (header::CONTENT_TYPE, content_type),
            // An image is never changed, only deleted.
            (header::CACHE_CONTROL, "private, max-age=86400".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        content,
    )
        .into_response())
}

fn consent_json(consent: &AdConsentState) -> Value {
    json!({
        "status": consent.answer.as_str(),
        "answeredAt": consent.answered_at_unix,
        "version": consent.question.version,
        "adultAge": consent.question.adult_age,
        "networks": consent.question.networks,
        "thirdPartyEnabled": consent.third_party_enabled,
        "adFree": consent.is_ad_free,
    })
}

async fn consent_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Handled {
    let consent = connected(database)?
        .ad_consent(player(&user)?)
        .await
        .map_err(failed)?;
    Ok(success(consent_json(&consent)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Answer {
    allow: bool,
    /// The question that was on the screen. Needed to allow.
    version: Option<i32>,
    /// The age that the player says to have reached. Needed to allow.
    adult_age: Option<i32>,
}

async fn answer_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    body: Result<Json<Answer>, JsonRejection>,
) -> Handled {
    let Json(answer) = body.map_err(|_| bad_request("allow is required"))?;
    let allowed = match (answer.allow, answer.version, answer.adult_age) {
        (false, ..) => None,
        (true, Some(version), Some(age)) => Some((version, age)),
        (true, ..) => return Err(bad_request("version and adultAge are required").into()),
    };
    let consent = connected(database)?
        .answer_ad_consent(player(&user)?, allowed)
        .await
        .map_err(failed)?;
    Ok(success(consent_json(&consent)))
}
