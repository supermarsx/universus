mod account;
mod achievements;
mod acs;
mod ads;
mod alliance;
mod analytics;
mod appeals;
mod auth;
mod chat;
mod colonies;
mod communications;
mod config;
mod debris;
mod fleet;
mod galaxy;
mod gameplay;
mod leaderboard;
mod marketplace;
mod mcp;
pub mod mcp_oauth;
mod messages;
mod missiles;
mod moons;
mod notifications;
mod oauth;
mod payments;
mod planet_images;
mod planets;
mod player_blocks;
mod privacy;
mod reports;
mod research;
mod rips;
mod second_factor;
mod shards;
mod shipyard;
mod shop;
mod shop_enhanced;
mod simulator;
pub(crate) mod staff_view;
mod themes;
pub(crate) mod universe;
mod users;

use axum::extract::DefaultBodyLimit;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{middleware, Extension, Json, Router};
use platform_db::Database;
use serde::Serialize;

use crate::accounts::AccountRepository;
use crate::authorization::{enforce_route_authorization, rule, ActorPolicy, RouteAuthorization};
use crate::providers::SignInProviders;
use crate::rate_limit::{enforce_rate_limits, RateLimits, MAX_BODY_BYTES};
use crate::request_counts::{count_requests, RequestCounter};
use crate::shard_route::route_to_shard;
use crate::state::AppState;

pub(crate) use auth::session_repository_error;
pub(crate) use gameplay::camel_case;

const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/health", ActorPolicy::Public),
    rule!("GET", "/api/health", ActorPolicy::Public),
    rule!("GET", "/metrics", ActorPolicy::Public),
    rule!("GET", "/ready", ActorPolicy::Public),
];

/// Policies of every route module. A module listed here must also be merged in
/// `feature_routes`. Tests compare the policies with the declared routes.
pub(crate) const POLICY_GROUPS: &[&[RouteAuthorization]] = &[
    POLICIES,
    account::POLICIES,
    achievements::POLICIES,
    acs::POLICIES,
    ads::POLICIES,
    alliance::POLICIES,
    analytics::POLICIES,
    appeals::POLICIES,
    auth::POLICIES,
    chat::POLICIES,
    colonies::POLICIES,
    communications::POLICIES,
    config::POLICIES,
    debris::POLICIES,
    fleet::POLICIES,
    galaxy::POLICIES,
    leaderboard::POLICIES,
    marketplace::POLICIES,
    mcp::POLICIES,
    mcp_oauth::POLICIES,
    messages::POLICIES,
    missiles::POLICIES,
    moons::POLICIES,
    notifications::POLICIES,
    oauth::POLICIES,
    payments::POLICIES,
    planet_images::POLICIES,
    planets::POLICIES,
    player_blocks::POLICIES,
    privacy::POLICIES,
    reports::POLICIES,
    research::POLICIES,
    rips::POLICIES,
    second_factor::POLICIES,
    shards::POLICIES,
    shipyard::POLICIES,
    shop::POLICIES,
    shop_enhanced::POLICIES,
    simulator::POLICIES,
    staff_view::POLICIES,
    themes::POLICIES,
    universe::POLICIES,
    users::POLICIES,
];

fn feature_routes() -> Router {
    Router::new()
        .merge(account::router())
        .merge(achievements::router())
        .merge(acs::router())
        .merge(ads::router())
        .merge(alliance::router())
        .merge(analytics::router())
        .merge(appeals::router())
        .merge(auth::router())
        .merge(chat::router())
        .merge(colonies::router())
        .merge(communications::router())
        .merge(config::router())
        .merge(debris::router())
        .merge(fleet::router())
        .merge(galaxy::router())
        .merge(leaderboard::router())
        .merge(marketplace::router())
        .merge(mcp::router())
        .merge(mcp_oauth::router())
        .merge(messages::router())
        .merge(missiles::router())
        .merge(moons::router())
        .merge(notifications::router())
        .merge(oauth::router())
        .merge(payments::router())
        .merge(planet_images::router())
        .merge(planets::router())
        .merge(player_blocks::router())
        .merge(privacy::router())
        .merge(reports::router())
        .merge(research::router())
        .merge(rips::router())
        .merge(second_factor::router())
        .merge(shards::router())
        .merge(shipyard::router())
        .merge(shop::router())
        .merge(shop_enhanced::router())
        .merge(simulator::router())
        .merge(staff_view::router())
        .merge(themes::router())
        .merge(universe::router())
        .merge(users::router())
}

#[derive(Serialize)]
struct ServiceStatus {
    status: &'static str,
    service: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    dependency: Option<&'static str>,
}

pub fn build_router(service_name: &'static str) -> Router {
    let db = Database::from_env();
    let accounts = AccountRepository::from_environment(db.clone());
    build_router_with_dependencies(service_name, db, accounts)
}

pub fn build_router_with_dependencies(
    service_name: &'static str,
    db: Option<Database>,
    accounts: AccountRepository,
) -> Router {
    build_router_with_providers(service_name, db, accounts, SignInProviders::shared())
}

pub fn build_router_with_providers(
    service_name: &'static str,
    db: Option<Database>,
    accounts: AccountRepository,
    providers: SignInProviders,
) -> Router {
    build_router_with_limits(
        service_name,
        db,
        accounts,
        providers,
        RateLimits::from_environment(),
    )
}

/// With limits that another router counts towards as well.
pub fn build_router_with_limits(
    service_name: &'static str,
    db: Option<Database>,
    accounts: AccountRepository,
    providers: SignInProviders,
    limits: RateLimits,
) -> Router {
    let counter = RequestCounter::default();
    build_router_with_counter(service_name, db, accounts, providers, limits, counter)
}

/// `counter` is what [`RequestCounter::write_down`] is called on.
pub fn build_router_with_counter(
    service_name: &'static str,
    db: Option<Database>,
    accounts: AccountRepository,
    providers: SignInProviders,
    limits: RateLimits,
    counter: RequestCounter,
) -> Router {
    Router::new()
        .route("/health", get(move || health(service_name)))
        .route("/api/health", get(move || health(service_name)))
        .route("/metrics", get(metrics))
        .route("/ready", get(move |accounts| ready(service_name, accounts)))
        .merge(feature_routes())
        // Layers run from the last one added to the first: authorization, then
        // counting, then rate limits, then shard selection, then the handler.
        .layer(middleware::from_fn(route_to_shard))
        .layer(middleware::from_fn(enforce_rate_limits))
        .layer(middleware::from_fn(count_requests))
        .layer(middleware::from_fn(enforce_route_authorization))
        .layer(Extension(counter))
        .layer(Extension(AppState::new()))
        .layer(Extension(accounts))
        .layer(Extension(providers))
        .layer(Extension(db))
        .layer(Extension(limits))
        // A route can set another limit for itself.
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
}

async fn health(service_name: &'static str) -> Json<ServiceStatus> {
    Json(ServiceStatus {
        status: "ok",
        service: service_name,
        dependency: None,
    })
}

async fn ready(
    service_name: &'static str,
    Extension(accounts): Extension<AccountRepository>,
) -> impl IntoResponse {
    let ready = accounts.ready().await.is_ok();
    let status = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        status,
        Json(ServiceStatus {
            status: if ready { "ok" } else { "unavailable" },
            service: service_name,
            dependency: Some("account-repository"),
        }),
    )
}

async fn metrics() -> impl IntoResponse {
    let body = "# HELP universus_gateway_up Service availability\n# TYPE universus_gateway_up gauge\nuniversus_gateway_up 1\n";
    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; version=0.0.4"),
        )],
        body,
    )
}
