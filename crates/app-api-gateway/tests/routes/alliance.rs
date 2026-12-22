//! Behaviour without a database. `alliance_postgres.rs` has the rest.

use app_api_gateway::authorization::{ActorPolicy, ROUTE_AUTHORIZATION};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

use super::*;

async fn call(method: &str, uri: &str, token: Option<&str>) -> StatusCode {
    let mut request = Request::builder().uri(uri).method(method);
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = build_router(TEST_SERVICE_NAME)
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    assert_eq!(response_json(response).await["success"], false);
    status
}

/// Every alliance route: method, a real path, and whether it needs a session.
fn routes() -> Vec<(&'static str, String, bool)> {
    let routes = ROUTE_AUTHORIZATION
        .iter()
        .filter(|rule| rule.path.starts_with("/api/alliance"))
        .map(|rule| {
            let path = rule
                .path
                .split('/')
                .map(|part| match part {
                    ":rank" => "member",
                    part if part.starts_with(':') => "1",
                    part => part,
                })
                .collect::<Vec<_>>()
                .join("/");
            (rule.method, path, rule.policy != ActorPolicy::Public)
        })
        .collect::<Vec<_>>();
    assert!(routes.len() > 30, "{}", routes.len());
    routes
}

#[tokio::test]
async fn alliance_routes_require_authentication_except_the_logo() {
    for (method, uri, needs_session) in routes() {
        assert_eq!(needs_session, !uri.ends_with("/1/logo"), "{method} {uri}");
        if needs_session {
            assert_eq!(
                call(method, &uri, None).await,
                StatusCode::UNAUTHORIZED,
                "{method} {uri}"
            );
        }
    }
}

/// There used to be a made-up alliance here.
#[tokio::test]
async fn alliances_without_a_database_are_unavailable() {
    let token = role_token("101", "Commander", "player");
    for (method, uri, _) in routes() {
        assert_eq!(
            call(method, &uri, Some(&token)).await,
            StatusCode::SERVICE_UNAVAILABLE,
            "{method} {uri}"
        );
    }
}
