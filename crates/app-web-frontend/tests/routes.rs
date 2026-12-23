use app_web_frontend::{build_router, build_router_with_state, AppState, SERVICE_NAME};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use hyper::body::to_bytes;
use serde_json::Value;
use tower::ServiceExt;

fn auth_token(user_id: &str, username: &str, role: &str) -> String {
    let config = platform_auth::AuthConfig {
        jwt_secret: "default-secret".to_string(),
        ..platform_auth::AuthConfig::default()
    };
    platform_auth::generate_token(&config, user_id, username, role, None).expect("generate token")
}

fn dev_token() -> String {
    auth_token("user-1", "player1", "user")
}

async fn response_body_text(response: axum::response::Response) -> String {
    let body = to_bytes(response.into_body()).await.unwrap();
    String::from_utf8(body.to_vec()).unwrap()
}

async fn response_json(response: axum::response::Response) -> Value {
    let body = to_bytes(response.into_body()).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}

async fn get_response(path: &str) -> axum::response::Response {
    get_response_with_token(path, None).await
}

async fn get_response_with_token(path: &str, token: Option<&str>) -> axum::response::Response {
    let mut request = Request::builder().uri(path).method("GET");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }

    build_router()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn health_returns_ok_with_service_name() {
    let response = get_response("/health").await;

    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["status"], "ok");
    assert_eq!(body["service"], SERVICE_NAME);
}

#[tokio::test]
async fn ready_returns_ok_with_service_name() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let upstream =
        axum::Router::new().route("/ready", axum::routing::get(|| async { StatusCode::OK }));
    let server = axum::Server::from_tcp(listener)
        .unwrap()
        .serve(upstream.into_make_service());
    let handle = tokio::spawn(async move {
        let _ = server.await;
    });
    let mut state = AppState::new(platform_auth::AuthConfig::default());
    state.api_gateway_url = format!("http://{address}");
    let response = build_router_with_state(state)
        .oneshot(Request::get("/ready").body(Body::empty()).unwrap())
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["status"], "ok");
    assert_eq!(body["service"], SERVICE_NAME);
    assert_eq!(body["dependency"], "app-api-gateway");
    handle.abort();
}

#[tokio::test]
async fn privacy_route_serves_real_self_service_contract() {
    let token = dev_token();
    let response = get_response_with_token("/account/privacy", Some(&token)).await;

    assert_eq!(response.status(), StatusCode::OK);
    let page = response_body_text(response).await;
    assert!(page.contains("data-view=\"privacy\""));
    // The calls and phrases are in the script of the page.
    let script = page
        .split('"')
        .find(|part| part.starts_with("/static/site.") && part.ends_with(".js"))
        .expect("script of the page");
    let body = page.clone() + &response_body_text(get_response(script).await).await;
    assert!(body.contains("/api/privacy/requests?limit=50"));
    assert!(body.contains("/api/privacy/communications"));
    assert!(body.contains("RESTRICT MY ACCOUNT"));
    assert!(body.contains("ERASE MY ACCOUNT"));
    assert!(body.contains("CANCEL REQUEST"));
    assert!(body.contains("/api/privacy/restriction/release"));
    assert!(body.contains("/api/privacy/consents/all"));
    assert!(body.contains("aria-live=\"polite\""));
    assert!(!body.contains("<section class=\"panel contract-gap\""));
    assert!(!body.contains("href=\"#\">Download"));
}

#[test]
fn compose_wires_frontend_to_container_gateway() {
    let compose_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("docker-compose.yml");
    let compose = std::fs::read_to_string(&compose_path)
        .unwrap_or_else(|error| panic!("read {}: {error}", compose_path.display()));
    let frontend = compose
        .split("  rust-web-frontend:")
        .nth(1)
        .and_then(|tail| tail.split("\n  rust-admin-api:").next())
        .expect("rust-web-frontend compose service");

    assert!(
        frontend.contains("API_GATEWAY_URL: http://rust-api-gateway:3000"),
        "frontend container must use service DNS instead of loopback"
    );
    assert!(frontend.contains("ACCESSIBILITY_EMAIL: ${ACCESSIBILITY_EMAIL:-}"));
}

#[test]
fn service_image_copies_runtime_planet_assets() {
    let dockerfile_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("Dockerfile.service");
    let dockerfile = std::fs::read_to_string(&dockerfile_path)
        .unwrap_or_else(|error| panic!("read {}: {error}", dockerfile_path.display()));

    assert!(
        dockerfile.contains("COPY assets /app/assets"),
        "runtime service image must include the asset tree served by app-web-frontend"
    );
}

#[test]
fn service_image_uses_a_fixed_exec_form_entrypoint() {
    let dockerfile_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("Dockerfile.service");
    let dockerfile = std::fs::read_to_string(&dockerfile_path)
        .unwrap_or_else(|error| panic!("read {}: {error}", dockerfile_path.display()));
    // Before it come the stages that build, and the one that writes new credentials.
    let (_, services) = dockerfile
        .split_once(" AS runtime\n")
        .or_else(|| dockerfile.split_once(" AS runtime\r\n"))
        .expect("the stage that every service image starts from");
    let entrypoints: Vec<&str> = services
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("ENTRYPOINT"))
        .collect();

    assert_eq!(
        entrypoints,
        [r#"ENTRYPOINT ["/usr/local/bin/service"]"#],
        "runtime startup must not depend on build-only ARG expansion or a shell"
    );
    assert!(
        dockerfile.contains(r#"ln -s "/usr/local/bin/${BIN_NAME}" /usr/local/bin/service"#),
        "the fixed entrypoint must resolve to the selected service binary"
    );
    assert!(
        !dockerfile.contains(r#"ENTRYPOINT ["/bin/sh", "-c""#),
        "service images must preserve argument boundaries with exec-form startup"
    );
}
