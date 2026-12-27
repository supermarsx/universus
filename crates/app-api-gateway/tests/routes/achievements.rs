//! Without a database. With one, see `rankings_postgres.rs`.

use axum::http::StatusCode;

use super::leaderboard::status;

#[tokio::test]
async fn achievements_are_never_invented() {
    for (uri, needs_player) in [
        ("/api/achievements", false),
        ("/api/achievements/badges", false),
        ("/api/achievements/rewards", false),
        ("/api/achievements/ladders", true),
        ("/api/achievements/check-in", true),
        ("/api/achievements/events", true),
        ("/api/achievements/ladders/1", true),
        ("/api/achievements/hall-of-fame", true),
    ] {
        let without = if needs_player {
            StatusCode::UNAUTHORIZED
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
        assert_eq!(status(uri, false).await, without, "{uri}");
        assert_eq!(
            status(uri, true).await,
            StatusCode::SERVICE_UNAVAILABLE,
            "{uri}"
        );
    }
}
