//! Without a database. With one, see `rankings_postgres.rs`.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

use super::*;

pub(super) async fn status(uri: &str, signed_in: bool) -> StatusCode {
    let mut request = Request::builder().uri(uri);
    if signed_in {
        request = request.header("authorization", format!("Bearer {}", dev_token()));
    }
    build_router(TEST_SERVICE_NAME)
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn rankings_need_a_player_and_a_database() {
    for uri in [
        "/api/leaderboard",
        "/api/leaderboard/players",
        "/api/leaderboard/alliances",
        "/api/leaderboard/global",
        "/api/leaderboard/history",
        "/api/users/leaderboard",
        "/api/users/1/profile",
    ] {
        assert_eq!(status(uri, false).await, StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(
            status(uri, true).await,
            StatusCode::SERVICE_UNAVAILABLE,
            "{uri}: no ranking is better than an invented one"
        );
    }
}
