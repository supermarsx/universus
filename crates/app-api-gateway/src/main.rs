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
        .uses("cache", move || {
            let limiter = limiter.clone();
            async move { limiter.answers().await }
        })
}

/// Connections that wait to be taken up. When many players come at once, the
/// system refuses those for whom there is no room.
const WAITING_CONNECTIONS: i32 = 4_096;

fn listen(addr: SocketAddr) -> std::io::Result<std::net::TcpListener> {
    let socket = if addr.is_ipv4() {
        tokio::net::TcpSocket::new_v4()?
    } else {
        tokio::net::TcpSocket::new_v6()?
    };
    // As the standard library does: elsewhere a restart would find its port
    // taken, while on Windows two services could then share one.
    #[cfg(not(windows))]
    socket.set_reuseaddr(true)?;
    socket.bind(addr)?;
    // Windows takes 200 at most, unless the number is negative (SOMAXCONN_HINT).
    let waiting = if cfg!(windows) {
        -WAITING_CONNECTIONS
    } else {
        WAITING_CONNECTIONS
    };
    tokio::net::TcpSocket::listen(socket, waiting as u32)?.into_std()
}

#[tokio::main]
async fn main() {
    platform_auth::configure_password_pepper().expect("Invalid password pepper configuration");
    let command: Vec<String> = std::env::args().skip(1).collect();
    if !command.is_empty() {
        std::process::exit(app_api_gateway::host::run(&command).await);
    }
    platform_observability::init(SERVICE_NAME);
    app_api_gateway::accounts::validate_runtime_configuration()
        .await
        .expect("invalid authentication/database runtime configuration");

    platform_tls::message_broker_url().expect("unclear message broker configuration");
    let proxies =
        platform_auth::TrustedProxies::from_env().expect("invalid trusted proxy configuration");
    let database = Database::from_env();
    if let Some(database) = &database {
        let connections = platform_config::parse_env("API_DATABASE_CONNECTIONS", 16_usize);
        database.allow_connections(connections.clamp(4, 200));
    }
    let accounts = AccountRepository::from_environment(database.clone());
    monitor(database.as_ref(), &accounts)
        .start()
        .expect("invalid METRICS_PORT");
    let app = routes::build_router_with_dependencies(SERVICE_NAME, database, accounts);
    let app = platform_observability::http::observe(with_client_address(app, proxies));
    let port = platform_config::parse_u16_env("PORT", DEFAULT_PORT);
    let addr = platform_observability::listen_address(port).expect("invalid LISTEN_ADDRESS");
    tracing::info!(service = SERVICE_NAME, %addr, "startup");

    let server = axum::Server::from_tcp(listen(addr).expect("the port cannot be opened"))
        .expect("the port cannot be served")
        .serve(app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(platform_observability::asked_to_stop());
    platform_observability::until_stopped(server)
        .await
        .expect("server failed");
}
