use axum::routing::{get, patch, post};
use axum::Router;
use platform_auth::Permission;

use crate::auth::{AdminPolicy, RoutePolicy};
use crate::response::not_implemented;
use crate::state::AppState;

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new(
        "GET",
        "/api/admin/dashboard",
        AdminPolicy::requires(Permission::MonitoringRead),
    ),
    RoutePolicy::new(
        "GET",
        "/api/admin/monitoring",
        AdminPolicy::requires(Permission::MonitoringRead),
    ),
    RoutePolicy::new(
        "GET",
        "/api/admin/analytics",
        AdminPolicy::requires(Permission::AnalyticsView),
    ),
    RoutePolicy::new(
        "GET",
        "/api/admin/events",
        AdminPolicy::requires(Permission::GameEvents),
    ),
    RoutePolicy::new(
        "GET",
        "/api/admin/status",
        AdminPolicy::requires(Permission::MonitoringRead),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/status/incidents",
        AdminPolicy::requires(Permission::MonitoringWrite),
    ),
    RoutePolicy::new(
        "PATCH",
        "/api/admin/status/incidents/:id",
        AdminPolicy::requires(Permission::MonitoringWrite),
    ),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/dashboard", get(not_implemented))
        .route("/api/admin/monitoring", get(not_implemented))
        .route("/api/admin/analytics", get(not_implemented))
        .route("/api/admin/events", get(not_implemented))
        .route("/api/admin/status", get(not_implemented))
        .route("/api/admin/status/incidents", post(not_implemented))
        .route("/api/admin/status/incidents/:id", patch(not_implemented))
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn unbuilt_routes_answer_not_implemented() {
        crate::tests::assert_not_implemented(super::POLICIES).await;
    }
}
