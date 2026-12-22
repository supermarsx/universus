use axum::routing::{get, post};
use axum::Router;

use crate::auth::{AdminPolicy, RoutePolicy};
use crate::response::not_implemented;
use crate::state::AppState;

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/settings", AdminPolicy::Admin),
    RoutePolicy::new("POST", "/api/admin/settings", AdminPolicy::Admin),
    RoutePolicy::new("PATCH", "/api/admin/settings", AdminPolicy::Admin),
    RoutePolicy::new("GET", "/api/admin/maintenance", AdminPolicy::Admin),
    RoutePolicy::new("POST", "/api/admin/maintenance/start", AdminPolicy::Admin),
    RoutePolicy::new("POST", "/api/admin/maintenance/stop", AdminPolicy::Admin),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/admin/settings",
            get(not_implemented)
                .post(not_implemented)
                .patch(not_implemented),
        )
        .route("/api/admin/maintenance", get(not_implemented))
        .route("/api/admin/maintenance/start", post(not_implemented))
        .route("/api/admin/maintenance/stop", post(not_implemented))
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn unbuilt_routes_answer_not_implemented() {
        crate::tests::assert_not_implemented(super::POLICIES).await;
    }
}
