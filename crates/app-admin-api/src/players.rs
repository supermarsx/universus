use axum::routing::{get, post};
use axum::Router;
use platform_auth::Permission;

use crate::auth::{AdminPolicy, RoutePolicy};
use crate::response::not_implemented;
use crate::state::AppState;

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new(
        "GET",
        "/api/admin/users",
        AdminPolicy::private_read(Permission::UserRead),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/users/:id/resources",
        AdminPolicy::destructive(Permission::GameResources),
    ),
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
