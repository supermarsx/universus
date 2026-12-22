use axum::routing::post;
use axum::Router;
use platform_auth::Permission;

use crate::auth::{AdminPolicy, RoutePolicy};
use crate::response::not_implemented;
use crate::state::AppState;

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new(
        "POST",
        "/api/admin/users/:id/block",
        AdminPolicy::destructive(Permission::UserBan),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/users/:id/unblock",
        AdminPolicy::destructive(Permission::UserBan),
    ),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/users/:id/block", post(not_implemented))
        .route("/api/admin/users/:id/unblock", post(not_implemented))
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn unbuilt_routes_answer_not_implemented() {
        crate::tests::assert_not_implemented(super::POLICIES).await;
    }
}
