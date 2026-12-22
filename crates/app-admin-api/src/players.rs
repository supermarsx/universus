use axum::routing::{get, post};
use axum::Router;

use crate::auth::{AdminPolicy, RoutePolicy};
use crate::response::not_implemented;
use crate::state::AppState;

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/users", AdminPolicy::Admin),
    RoutePolicy::new("POST", "/api/admin/users/:id/resources", AdminPolicy::Admin),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/users", get(not_implemented))
        .route("/api/admin/users/:id/resources", post(not_implemented))
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn unbuilt_routes_answer_not_implemented() {
        crate::tests::assert_not_implemented(super::POLICIES).await;
    }
}
