//! Optional usage analytics. Nothing is collected without consent.

use axum::extract::{rejection::JsonRejection, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_db::{AnalyticsEvent, AnalyticsUsage, Database, ANALYTICS_USAGE_MAX_DAYS};
use platform_observability::metrics::Counter;
use serde::Deserialize;

use crate::auth_guard::AuthUser;
use crate::authorization::{numeric_subject, rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, service_unavailable, success};
use crate::shard_route::Places;
use crate::state::AppState;

const UNAVAILABLE: &str = "Analytics are unavailable";

static AROUND_THE_BROKER: Counter = Counter::new(
    "universus_analytics_direct_total",
    "Usage events that the message broker did not take, stored directly in the database",
    &[],
);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnalyticsEventRequest {
    event_type: String,
    properties: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct UsageQuery {
    days: Option<i32>,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("POST", "/api/analytics/events", ActorPolicy::Player),
    rule!("GET", "/api/analytics/usage", ActorPolicy::Admin),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/analytics/events", post(track_event_handler))
        .route("/api/analytics/usage", get(usage_handler))
}

/// Answers what really happened to the event:
///
/// * 200 `stored`, `recorded: true`: it is in the database.
/// * 202 `queued`, `recorded: false`: the broker has it safely; the worker
///   stores it.
/// * 200 `consent_required`, `recorded: false`: it was not kept anywhere.
/// * 503: it could not be kept.
async fn track_event_handler(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Extension(app_state): Extension<AppState>,
    payload: Result<Json<AnalyticsEventRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid analytics payload");
    };
    let Ok(user_id) = i32::try_from(numeric_subject(&user.user_id)) else {
        return bad_request("Invalid user id");
    };
    // The shape is checked before consent, so that a wrong call is noticed even
    // while nobody consents. The universe is filled in below.
    let properties = input.properties.as_ref();
    if let Err(error) = AnalyticsEvent::new(1, user_id, &input.event_type, properties) {
        return bad_request(&format!("Invalid analytics event: {error}"));
    }
    let Some(database) = db else {
        return service_unavailable(UNAVAILABLE);
    };
    let universe_id = match database.analytics_consent(user_id).await {
        Ok(Some(universe_id)) => universe_id,
        Ok(None) => return outcome(StatusCode::OK, "consent_required", false),
        Err(error) => return unavailable("analytics consent check failed", &error),
    };
    let event = match AnalyticsEvent::new(universe_id, user_id, &input.event_type, properties) {
        Ok(event) => event,
        Err(error) => return bad_request(&format!("Invalid analytics event: {error}")),
    };

    if let Some(publisher) = app_state.analytics_publisher() {
        match publisher.publish(&event).await {
            Ok(()) => return outcome(StatusCode::ACCEPTED, "queued", false),
            Err(error) => {
                AROUND_THE_BROKER.add(&[], 1);
                tracing::warn!(%error, "analytics queue unavailable, storing the event directly")
            }
        }
    }
    match database.store_analytics_events(&[event]).await {
        // A duplicate was queued without a confirmation and is stored already.
        Ok(result) if result.stored + result.duplicates == 1 => {
            outcome(StatusCode::OK, "stored", true)
        }
        Ok(_) => outcome(StatusCode::OK, "consent_required", false),
        Err(error) => unavailable("storing an analytics event failed", &error),
    }
}

async fn usage_handler(places: Places, Query(query): Query<UsageQuery>) -> Response {
    let days = query.days.unwrap_or(7);
    if !(1..=ANALYTICS_USAGE_MAX_DAYS).contains(&days) {
        return bad_request(&format!("days must be 1 to {ANALYTICS_USAGE_MAX_DAYS}"));
    }
    let mut parts = Vec::new();
    for database in places.all() {
        match database.analytics_usage(days).await {
            Ok(usage) => parts.push(usage),
            Err(error) => return unavailable("reading analytics usage failed", &error),
        }
    }
    let Some(usage) = parts.into_iter().reduce(together) else {
        return service_unavailable(UNAVAILABLE);
    };
    success(serde_json::json!({
        "days": days,
        "totalEvents": usage.total_events,
        "activeUsers": usage.active_users,
        "eventsByType": usage
            .by_type
            .iter()
            .map(|row| serde_json::json!({ "eventType": row.event_type, "count": row.count }))
            .collect::<Vec<_>>(),
        "eventsByDay": usage
            .by_day
            .iter()
            .map(|row| serde_json::json!({
                "day": row.day, "count": row.events, "activeUsers": row.active_users
            }))
            .collect::<Vec<_>>()
    }))
}

/// The figures of two shards as one. No player is on both.
fn together(mut sum: AnalyticsUsage, more: AnalyticsUsage) -> AnalyticsUsage {
    sum.total_events += more.total_events;
    sum.active_users += more.active_users;
    for row in more.by_type {
        match sum
            .by_type
            .iter_mut()
            .find(|known| known.event_type == row.event_type)
        {
            Some(known) => known.count += row.count,
            None => sum.by_type.push(row),
        }
    }
    sum.by_type.sort_by(|left, right| {
        (right.count, &left.event_type).cmp(&(left.count, &right.event_type))
    });
    for row in more.by_day {
        match sum.by_day.iter_mut().find(|known| known.day == row.day) {
            Some(known) => {
                known.events += row.events;
                known.active_users += row.active_users;
            }
            None => sum.by_day.push(row),
        }
    }
    sum.by_day.sort_by(|left, right| left.day.cmp(&right.day));
    sum
}

fn outcome(code: StatusCode, status: &str, recorded: bool) -> Response {
    let body = success(serde_json::json!({ "status": status, "recorded": recorded }));
    (code, body).into_response()
}

fn unavailable(what: &str, error: &str) -> Response {
    tracing::error!(%error, "{what}");
    service_unavailable(UNAVAILABLE)
}
