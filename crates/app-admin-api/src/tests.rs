use std::collections::BTreeSet;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use hyper::body::to_bytes;
use platform_db::AuthSessionCreateInput;
use platform_testkit::TestDatabase;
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
    "GET /api/admin/shards/:shard_id/migrations",
    "POST /api/admin/shards/:shard_id/migrations/run",
    "GET /api/admin/privacy/requests",
    "GET /api/admin/privacy/requests/:request_id",
    "POST /api/admin/privacy/requests/:request_id/decisions",
    "GET /api/admin/privacy/restrictions/:user_id",
    "POST /api/admin/privacy/restrictions/:user_id/release",
    "POST /api/admin/privacy/retention/run",
    "GET /api/admin/privacy/retention/settings",
    "PUT /api/admin/privacy/retention/settings",
];

struct Site {
    db: TestDatabase,
    app: Router,
}

impl Site {
    async fn open() -> Self {
        let db = TestDatabase::create().await;
        let database = db.database();
        // As the service does at its start.
        database.ensure_admin_site_address().await.unwrap();
        let app = build_router(AppState::new(database));
        Self { db, app }
    }

    /// The access token of a new account. With a role, the admin site is open
    /// for its session.
    async fn sign_in(&self, name: &str, role: Option<&str>) -> String {
        let user_id: i32 = self
            .db
            .client()
            .await
            .query_one(
                "INSERT INTO users (username, email, password_hash, universe_id)
                 VALUES ($1::TEXT, $1::TEXT || '@example.test', '!test!', 1) RETURNING id",
                &[&name],
            )
            .await
            .unwrap()
            .get(0);
        if let Some(role) = role {
            self.db.grant_staff_role(user_id, role).await;
        }
        let issue = self
            .db
            .database()
            .create_auth_session(AuthSessionCreateInput {
                account_id: user_id.to_string(),
                session_id: platform_auth::generate_secure_id(),
                family_id: platform_auth::generate_secure_id(),
                refresh_token_digest: platform_auth::refresh_token_digest(name).to_vec(),
                refresh_expiry_seconds: 86_400,
                max_active_sessions: 5,
                device_label: None,
                ip_digest: None,
                user_agent_digest: None,
                account_throttle_digest: vec![1; 32],
            })
            .await
            .unwrap();
        if role.is_some() {
            self.db.open_staff_session(&issue.session_id).await;
        }
        platform_auth::generate_session_token_with_email(
            &platform_auth::AuthConfig::from_env(),
            &issue.principal.user_id,
            &issue.principal.username,
            None,
            // Nobody believes the role in the token.
            "superadmin",
            Some(issue.principal.universe_id),
            &issue.session_id,
            issue.principal.auth_epoch,
        )
        .unwrap()
    }
}

async fn call(app: &Router, method: &str, path: &str, token: Option<&str>) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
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
    let site = Site::open().await;
    let app = &site.app;
    let player_token = site.sign_in("RoutePlayer", None).await;
    for route in route_policies() {
        let path = concrete(route.path);
        let label = format!("{} {}", route.method, route.path);
        let (anonymous, _) = call(app, route.method, &path, None).await;
        if route.policy == AdminPolicy::Public {
            assert_eq!(anonymous, StatusCode::OK, "{label}");
            continue;
        }
        assert_eq!(anonymous, StatusCode::UNAUTHORIZED, "{label}");
        let (player, _) = call(app, route.method, &path, Some(&player_token)).await;
        assert_eq!(player, StatusCode::FORBIDDEN, "{label}");
    }
}

/// Called from each module that still has unbuilt routes, so that whoever
/// builds one replaces the assertion in the same file.
pub(crate) async fn assert_not_implemented(policies: &[RoutePolicy]) {
    let site = Site::open().await;
    let token = site.sign_in("RouteAdmin", Some("superadmin")).await;
    assert!(!policies.is_empty());
    for route in policies {
        let (status, body) =
            call(&site.app, route.method, &concrete(route.path), Some(&token)).await;
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "{route:?}");
        assert_eq!(
            body,
            json!({"status": "error", "error": "not_implemented"}),
            "{route:?}"
        );
    }
}

/// Methods of the router functions, as they appear in the sources.
fn mounted_routes() -> BTreeSet<String> {
    let mut mounted = BTreeSet::new();
    for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() {
        let path = entry.unwrap().path();
        if path.ends_with("tests.rs") {
            continue;
        }
        let source = std::fs::read_to_string(path).unwrap();
        for (start, _) in source.match_indices(".route(") {
            let call = &source[start + ".route(".len()..];
            let mut depth = 1;
            let end = call
                .char_indices()
                .find(|(_, character)| {
                    depth += match character {
                        '(' => 1,
                        ')' => -1,
                        _ => 0,
                    };
                    depth == 0
                })
                .unwrap()
                .0;
            let call = &call[..end];
            let path = call.split('"').nth(1).unwrap();
            let handlers = call.rsplit('"').next().unwrap();
            let mut found = false;
            for method in ["get", "post", "put", "patch", "delete"] {
                let named = handlers
                    .match_indices(&format!("{method}("))
                    .any(|(at, _)| {
                        !handlers[..at]
                            .ends_with(|before: char| before.is_alphanumeric() || before == '_')
                    });
                if named {
                    found = true;
                    mounted.insert(format!("{} {path}", method.to_uppercase()));
                }
            }
            // `any`, `on` and `route_service` would hide methods from this test.
            assert!(found, "cannot tell the method of {path}");
        }
        for hidden in ["route_service(", ".nest("] {
            assert!(!source.contains(hidden), "routes hidden behind {hidden}");
        }
    }
    mounted
}

/// Scans the sources, because axum cannot list a router's routes: a route that
/// is mounted without a policy fails here, and the guard refuses it at run time.
#[test]
fn every_mounted_route_has_a_policy() {
    let listed = route_policies()
        .iter()
        .map(|route| format!("{} {}", route.method, route.path))
        .collect::<BTreeSet<_>>();
    assert_eq!(mounted_routes(), listed);
}

/// Routes outside the permission system are these and no others.
#[test]
fn only_known_routes_need_no_permission() {
    let open: Vec<_> = route_policies()
        .into_iter()
        .filter(|route| !matches!(route.policy, AdminPolicy::Permission { .. }))
        .map(|route| format!("{} {}", route.method, route.path))
        .collect();
    assert_eq!(
        open,
        [
            "GET /health",
            "GET /ready",
            "GET /status",
            "GET /api/admin/site-address",
            "GET /api/admin/session",
            "POST /api/admin/session",
            "DELETE /api/admin/session",
            "POST /api/admin/session/activation",
            // Every open staff session needs it, whatever its role.
            "GET /api/admin/revision",
            // Counts only what the roles allow.
            "GET /api/admin/waiting",
            // Names of servers and universes, for pages that ask which one. An
            // open staff session is needed; see `places`.
            "GET /api/admin/places",
        ]
    );
}

#[tokio::test]
async fn a_route_without_a_policy_is_refused_at_run_time() {
    let site = Site::open().await;
    let token = site.sign_in("RouteAdmin", Some("superadmin")).await;
    let state = AppState::new(site.db.database());
    let app = Router::new()
        .route("/api/admin/forgotten", get(service_status))
        .route_layer(middleware::from_fn_with_state(state, auth::require_staff));
    let (status, body) = call(&app, "GET", "/api/admin/forgotten", Some(&token)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body["error"], "route_policy_missing");
}

#[tokio::test]
async fn health_endpoint_returns_service_status() {
    let (status, body) = call(&Site::open().await.app, "GET", "/health", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({"status": "ok", "service": "app-admin-api"}));
}

#[tokio::test]
async fn unknown_admin_route_returns_not_found() {
    let (status, _) = call(
        &Site::open().await.app,
        "GET",
        "/api/admin/not-a-route",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
