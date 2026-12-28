#![forbid(unsafe_code)]

use axum::extract::DefaultBodyLimit;
use axum::middleware;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

pub mod achievements;
pub mod ads;
pub mod anticheat;
pub mod audit;
pub mod auth;
pub mod bots;
pub mod commands;
pub mod config;
pub mod dashboard;
pub mod deliveries;
pub mod figures;
pub mod grants;
pub mod mcp_approvals;
pub mod mcp_changes;
pub mod mcp_places;
pub mod mcp_policy;
pub mod moderation;
pub mod payments;
pub mod support;
pub mod platform;
pub mod players;
pub mod privacy;
pub mod promotions;
pub mod rbac;
pub mod response;
pub mod routing;
pub mod shards;
pub mod staff_chat;
pub mod site_address;
pub mod site_watch;
pub mod state;
pub mod universes;

use auth::{AdminPolicy, RoutePolicy};
use state::AppState;

pub const SERVICE_NAME: &str = "app-admin-api";
/// SEC-007.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

/// Routes served outside every admin guard.
pub const PUBLIC_POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/health", AdminPolicy::Public),
    RoutePolicy::new("GET", "/ready", AdminPolicy::Public),
    RoutePolicy::new("GET", "/status", AdminPolicy::Public),
    RoutePolicy::new("GET", site_address::DIGEST_PATH, AdminPolicy::Public),
];

/// The authorization table of the whole service, assembled from the modules.
pub fn route_policies() -> Vec<RoutePolicy> {
    [
        PUBLIC_POLICIES,
        achievements::POLICIES,
        ads::POLICIES,
        anticheat::POLICIES,
        audit::POLICIES,
        auth::POLICIES,
        bots::POLICIES,
        config::POLICIES,
        dashboard::POLICIES,
        deliveries::POLICIES,
        grants::POLICIES,
        staff_chat::POLICIES,
        mcp_approvals::POLICIES,
        mcp_policy::POLICIES,
        moderation::POLICIES,
        payments::POLICIES,
        support::POLICIES,
        platform::POLICIES,
        players::POLICIES,
        privacy::POLICIES,
        promotions::POLICIES,
        rbac::POLICIES,
        shards::POLICIES,
        site_address::POLICIES,
        universes::POLICIES,
    ]
    .concat()
}

/// With several shards, a request goes to the one it is about.
pub fn build_router(state: AppState) -> Router {
    if state.router.only_shard().is_some() {
        shard_router(state)
    } else {
        routing::across_shards(&state, shard_router)
    }
}

/// Every admin route shares one guard. The privacy routes check the tenant and
/// the database role once more behind it.
fn shard_router(state: AppState) -> Router {
    let admin_router = Router::new()
        .merge(achievements::router())
        .merge(ads::router())
        .merge(anticheat::router())
        .merge(audit::router())
        .merge(auth::router())
        .merge(bots::router())
        .merge(config::router())
        .merge(dashboard::router())
        .merge(deliveries::router())
        .merge(grants::router())
        .merge(staff_chat::router())
        .merge(mcp_approvals::router())
        .merge(mcp_policy::router())
        .merge(moderation::router())
        .merge(payments::router())
        .merge(support::router())
        .merge(platform::router())
        .merge(players::router())
        .merge(promotions::router())
        .merge(rbac::router())
        .merge(shards::router())
        .merge(site_address::router())
        .merge(universes::router())
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_staff,
        ));

    let privacy_router = privacy::router(state.clone());

    Router::new()
        .route("/health", get(service_status))
        .route("/ready", get(service_status))
        .route("/status", get(service_status))
        .route("/api/admin/site-address", get(site_address::digest))
        .merge(admin_router)
        .with_state(state)
        .merge(privacy_router)
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
}

#[derive(Serialize)]
struct ServiceStatus {
    status: &'static str,
    service: &'static str,
}

async fn service_status() -> Json<ServiceStatus> {
    Json(ServiceStatus {
        status: "ok",
        service: SERVICE_NAME,
    })
}

#[cfg(test)]
pub(crate) mod tests;
