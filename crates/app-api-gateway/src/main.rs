use std::net::SocketAddr;

use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::auth_guard::with_client_address;
use app_api_gateway::routes;
use platform_db::Database;
use platform_observability::Monitor;
use platform_policy::RateLimiter;

const SERVICE_NAME: &str = "app-api-gateway";
const DEFAULT_PORT: u16 = 3000;

/// With several shards the gateway goes on when one of them stops, so only what
/// [`AccountRepository::ready`] looks at is needed.
fn monitor(database: Option<&Database>, accounts: &AccountRepository) -> Monitor {
    let limiter = RateLimiter::from_env().expect("invalid rate limit configuration");
    let monitor = match database {
        Some(database) if accounts.several_shards().is_none() => database.monitor(),
        _ => Monitor::new(),
    };
    let accounts = accounts.clone();
    monitor
        .needs("accounts", move || {
            let accounts = accounts.clone();
            async move { accounts.ready().await.map_err(|error| format!("{error:?}")) }
        })
        .uses("redis", move || {
            let limiter = limiter.clone();
            async move { limiter.answers().await }
        })
}

#[tokio::main]
async fn main() {
    platform_observability::init(SERVICE_NAME);
    app_api_gateway::accounts::validate_runtime_configuration()
        .await
        .expect("invalid authentication/database runtime configuration");

    let proxies =
        platform_auth::TrustedProxies::from_env().expect("invalid trusted proxy configuration");
    let database = Database::from_env();
    let accounts = AccountRepository::from_environment(database.clone());
    monitor(database.as_ref(), &accounts)
        .start()
        .expect("invalid METRICS_PORT");
    let app = routes::build_router_with_dependencies(SERVICE_NAME, database, accounts);
    let app = platform_observability::http::observe(with_client_address(app, proxies));
    let port = platform_config::parse_u16_env("PORT", DEFAULT_PORT);
    let addr = platform_observability::listen_address(port).expect("invalid LISTEN_ADDRESS");
    tracing::info!(service = SERVICE_NAME, %addr, "startup");

    let server = axum::Server::bind(&addr)
        .serve(app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(platform_observability::asked_to_stop());
    platform_observability::until_stopped(server)
        .await
        .expect("server failed");
}
