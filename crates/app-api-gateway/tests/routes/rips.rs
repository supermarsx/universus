use axum::http::StatusCode;
use serde_json::json;

use super::*;

/// MOO-036: there is no separate direct route.
#[tokio::test]
async fn the_direct_route_to_destroy_a_moon_is_gone() {
    let app = build_router(TEST_SERVICE_NAME);
    let request = json!({ "sourceMoonId": 101, "targetMoonId": 202, "numDeathstars": 5 });
    let response = post_as_commander(app, "/api/rips/destroyMoon", request).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}
