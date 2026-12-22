use std::collections::BTreeSet;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use hyper::body::to_bytes;
use serde_json::{json, Value};
use tower::ServiceExt;

use super::*;

/// Every route `main` served before the split, method first.
const ROUTES: &[&str] = &[
    "GET /health",
    "GET /ready",
    "GET /status",
    "GET /api/admin/dashboard",
    "GET /api/admin/users",
    "GET /api/admin/monitoring",
    "GET /api/admin/settings",
    "POST /api/admin/settings",
    "PATCH /api/admin/settings",
    "GET /api/admin/analytics",
    "GET /api/admin/audit",
    "GET /api/admin/status",
    "POST /api/admin/users/:id/block",
    "POST /api/admin/users/:id/unblock",
    "POST /api/admin/users/:id/resources",
    "POST /api/admin/maintenance/start",
    "POST /api/admin/maintenance/stop",
    "GET /api/admin/maintenance",
    "GET /api/admin/events",
    "POST /api/admin/status/incidents",
    "PATCH /api/admin/status/incidents/:id",
    "GET /api/admin/tenants/:tenant_id/migrations",
    "POST /api/admin/tenants/:tenant_id/migrations/run",
    "POST /api/admin/tenants/:tenant_id/migrations/rollback",
    "GET /api/admin/privacy/requests",
    "GET /api/admin/privacy/requests/:request_id",
    "POST /api/admin/privacy/requests/:request_id/decisions",
    "GET /api/admin/privacy/restrictions/:user_id",
    "POST /api/admin/privacy/restrictions/:user_id/release",
    "POST /api/admin/privacy/retention/run",
    "GET /api/admin/privacy/retention/settings",
    "PUT /api/admin/privacy/retention/settings",
];

/// The pool connects lazily, so no test here touches a database.
fn app() -> Router {
    let database =
        platform_db::Database::from_database_url("postgres://unused:unused@127.0.0.1:1/unused")
            .expect("lazy pool");
    build_router(AppState::new(database))
}

fn token(role: &str) -> String {
    platform_auth::generate_token(
        &platform_auth::AuthConfig::from_env(),
        "route-test",
        "Route Test",
        role,
        None,
    )
    .expect("generate token")
}

async fn call(app: &Router, method: &str, path: &str, role: Option<&str>) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(role) = role {
        request = request.header("authorization", format!("Bearer {}", token(role)));
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body()).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

fn concrete(path: &str) -> String {
    path.split('/')
        .map(|part| if part.starts_with(':') { "1" } else { part })
        .collect::<Vec<_>>()
        .join("/")
}

#[test]
fn policy_table_lists_each_route_exactly_once() {
    let policies = route_policies();
    let listed = policies
        .iter()
        .map(|route| format!("{} {}", route.method, route.path))
        .collect::<BTreeSet<_>>();
    assert_eq!(listed.len(), policies.len(), "duplicate policy");
    let missing = ROUTES
        .iter()
        .filter(|route| !listed.contains(**route))
        .collect::<Vec<_>>();
    assert!(missing.is_empty(), "missing: {missing:?}");
}

#[tokio::test]
async fn every_listed_route_is_mounted_and_enforces_its_policy() {
    let app = app();
    for route in route_policies() {
        let path = concrete(route.path);
        let label = format!("{} {}", route.method, route.path);
        let (anonymous, _) = call(&app, route.method, &path, None).await;
        if route.policy == AdminPolicy::Public {
            assert_eq!(anonymous, StatusCode::OK, "{label}");
            continue;
        }
        assert_eq!(anonymous, StatusCode::UNAUTHORIZED, "{label}");
        let (player, _) = call(&app, route.method, &path, Some("player")).await;
        assert_eq!(player, StatusCode::FORBIDDEN, "{label}");
    }
}

/// Called from each module that still has unbuilt routes, so that whoever
/// builds one replaces the assertion in the same file.
pub(crate) async fn assert_not_implemented(policies: &[RoutePolicy]) {
    let app = app();
    assert!(!policies.is_empty());
    for route in policies {
        let (status, body) = call(&app, route.method, &concrete(route.path), Some("admin")).await;
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "{route:?}");
        assert_eq!(
            body,
            json!({"status": "error", "error": "not_implemented"}),
            "{route:?}"
        );
    }
}

/// Scans the sources, because axum cannot list a router's routes: a path that
/// is mounted without a policy fails here.
#[test]
fn every_mounted_path_has_a_policy() {
    let mut mounted = BTreeSet::new();
    for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() {
        let path = entry.unwrap().path();
        if path.ends_with("tests.rs") {
            continue;
        }
        let source = std::fs::read_to_string(path).unwrap();
        for call in source.split(".route(").skip(1) {
            mounted.insert(call.split('"').nth(1).unwrap().to_string());
        }
    }
    let listed = route_policies()
        .iter()
        .map(|route| route.path.to_string())
        .collect::<BTreeSet<_>>();
    assert_eq!(mounted, listed);
}

#[tokio::test]
async fn health_endpoint_returns_service_status() {
    let (status, body) = call(&app(), "GET", "/health", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({"status": "ok", "service": "app-admin-api"}));
}

#[tokio::test]
async fn unknown_admin_route_returns_not_found() {
    let (status, _) = call(&app(), "GET", "/api/admin/not-a-route", Some("admin")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
