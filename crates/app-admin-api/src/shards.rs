use axum::routing::{get, post};
use axum::Router;
use platform_auth::Permission;

use crate::auth::{AdminPolicy, RoutePolicy};
use crate::response::not_implemented;
use crate::state::AppState;

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new(
        "GET",
        "/api/admin/tenants/:tenant_id/migrations",
        AdminPolicy::requires(Permission::ServerMigrations),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/tenants/:tenant_id/migrations/run",
        AdminPolicy::destructive(Permission::ServerMigrations),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/tenants/:tenant_id/migrations/rollback",
        AdminPolicy::destructive(Permission::ServerMigrations),
    ),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/admin/tenants/:tenant_id/migrations",
            get(not_implemented),
        )
        .route(
            "/api/admin/tenants/:tenant_id/migrations/run",
            post(not_implemented),
        )
        .route(
            "/api/admin/tenants/:tenant_id/migrations/rollback",
            post(not_implemented),
        )
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn unbuilt_routes_answer_not_implemented() {
        crate::tests::assert_not_implemented(super::POLICIES).await;
    }
}
