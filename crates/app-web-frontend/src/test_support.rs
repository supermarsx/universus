//! Helpers shared by the unit tests of all modules.

use axum::http::StatusCode;
use axum::Router;
use platform_auth::AuthConfig;

use crate::{build_router_with_state, AppState};

pub(crate) fn test_auth_config() -> AuthConfig {
    AuthConfig {
        jwt_secret: "test-frontend-secret".to_string(),
        jwt_expiry_seconds: 86_400,
        ..AuthConfig::default()
    }
}

pub(crate) fn test_state() -> AppState {
    let mut state = AppState::new(test_auth_config());
    state.assets_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .to_string_lossy()
        .into_owned();
    state
}

/// Where no gateway answers. Not a port that was taken and let go again: the
/// next test may get that one, and with it the calls meant for nobody.
pub(crate) const NO_GATEWAY: &str = "http://127.0.0.1:1";

pub(crate) fn test_router() -> Router {
    build_router_with_state(test_state())
}

pub(crate) async fn ready_gateway(status: StatusCode) -> (AppState, tokio::task::JoinHandle<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let upstream = Router::new().route("/ready", axum::routing::get(move || async move { status }));
    let server = axum::Server::from_tcp(listener)
        .unwrap()
        .serve(upstream.into_make_service());
    let handle = tokio::spawn(async move {
        let _ = server.await;
    });
    let mut state = test_state();
    state.api_gateway_url = format!("http://{address}");
    (state, handle)
}

pub(crate) fn generate_token(user_id: &str, username: &str, role: &str) -> String {
    let config = test_auth_config();
    platform_auth::generate_token(&config, user_id, username, role, None).unwrap()
}

pub(crate) fn user_token() -> String {
    generate_token("user-1", "player1", "user")
}

pub(crate) fn admin_token() -> String {
    generate_token("admin-1", "admin_user", "admin")
}
