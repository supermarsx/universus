//! Behaviour without a database. `marketplace_postgres.rs` has the rest.

use app_api_gateway::authorization::{ActorPolicy, ROUTE_AUTHORIZATION};
use axum::http::StatusCode;
use serde_json::json;

use super::*;

#[tokio::test]
async fn marketplace_without_a_database_is_unavailable_and_invents_nothing() {
    let app = build_router(TEST_SERVICE_NAME);
    let order = json!({
        "commandId": "one", "planetId": 1,
        "offered": { "resource": "metal", "amount": 3 },
        "wanted": { "resource": "crystal", "amount": 2 },
        "ships": { "small_cargo": 1 }
    });
    for uri in [
        "/api/marketplace/listings",
        "/api/marketplace/listings/quote",
        "/api/marketplace/listings/1/accept",
    ] {
        let answer = post_as_commander(app.clone(), uri, order.clone()).await;
        assert_eq!(answer.status(), StatusCode::SERVICE_UNAVAILABLE, "{uri}");
        assert_eq!(response_json(answer).await["success"], false);
    }
}

#[test]
fn every_marketplace_route_needs_a_player() {
    let routes = ROUTE_AUTHORIZATION
        .iter()
        .filter(|rule| rule.path.starts_with("/api/marketplace"))
        .collect::<Vec<_>>();
    assert_eq!(routes.len(), 11);
    assert!(routes.iter().all(|rule| rule.policy == ActorPolicy::Player));
}
