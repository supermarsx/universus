//! The routes of the bot API. That it takes roles from live sessions is tested
//! with all services in `app-admin-api/tests/other_services_postgres.rs`.

use app_bot_api::{build_router_with, MAX_BODY_BYTES};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use hyper::body::to_bytes;
use platform_db::Database;
use serde_json::Value;
use tower::ServiceExt;

#[path = "../../platform-db/tests/bot_support/mod.rs"]
mod bot_support;
use bot_support::Yard;

const PROCESS: &str = "POST /api/admin/bots/process-all";

fn service_token(scope: &str) -> String {
    platform_auth::generate_service_token(
        &platform_auth::AuthConfig::from_env(),
        "app-bot-worker-test",
        "universus",
        &[scope],
        3_600,
    )
    .expect("service token")
}

async fn ask(app: &Router, route: &str, token: Option<&str>, body: Body) -> (StatusCode, Value) {
    let (method, path) = route.split_once(' ').unwrap();
    let mut request = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let answer = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = answer.status();
    let body = to_bytes(answer.into_body()).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test(flavor = "multi_thread")]
async fn worker_wait_wakes_on_committed_schedule_changes_without_playing_a_turn() {
    let yard = Yard::create().await;
    let app = build_router_with(Some(yard.database.clone()));
    assert_eq!(yard.database.bot_deadline().await.unwrap(), None);
    yard.bots(1, None, 5).await;
    assert_eq!(
        yard.database.bot_deadline().await.unwrap(),
        Some(std::time::Duration::ZERO)
    );
    yard.run("UPDATE bots SET state='paused'").await;
    assert_eq!(yard.database.bot_deadline().await.unwrap(), None);
    yard.run("UPDATE bots SET state='active', next_turn_at=now()+interval '1 hour'")
        .await;
    assert!(
        yard.database
            .bot_deadline()
            .await
            .unwrap()
            .unwrap()
            .as_secs()
            > 3500
    );
    let request = |scope| {
        Request::post("/api/admin/bots/process-all")
            .header("authorization", format!("Bearer {}", service_token(scope)))
            .header("x-universus-bot-wait", "1")
            .body(Body::empty())
            .unwrap()
    };
    let denied = app.clone().oneshot(request("other.scope")).await.unwrap();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let mut waiting = tokio::spawn(app.oneshot(request("bot.process")));
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(500), &mut waiting)
            .await
            .is_err()
    );
    yard.run("UPDATE bots SET next_turn_at=now()-interval '1 second'")
        .await;
    let reply = tokio::time::timeout(std::time::Duration::from_secs(8), waiting)
        .await
        .expect("schedule change must wake the worker before the safety poll")
        .unwrap()
        .unwrap();
    assert_eq!(reply.status(), StatusCode::OK);
    assert_eq!(yard.number("SELECT SUM(turns)::BIGINT FROM bots").await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_worker_lets_the_bots_play() {
    let yard = Yard::create().await;
    yard.bots(3, None, 5).await;
    let app = build_router_with(Some(yard.db.database()));
    let token = service_token("bot.process");

    let (status, _) = ask(&app, "GET /ready", None, Body::empty()).await;
    assert_eq!(status, StatusCode::OK);
    for (token, expected) in [
        (None, StatusCode::UNAUTHORIZED),
        (Some("nonsense"), StatusCode::UNAUTHORIZED),
        (
            Some(service_token("other.scope").as_str()),
            StatusCode::FORBIDDEN,
        ),
    ] {
        let (status, _) = ask(&app, PROCESS, token, Body::empty()).await;
        assert_eq!(status, expected);
    }
    // The worker does this one thing.
    let (status, _) = ask(&app, "GET /api/admin/bots", Some(&token), Body::empty()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(yard.number("SELECT SUM(turns)::BIGINT FROM bots").await, 0);

    let (status, body) = ask(&app, PROCESS, Some(&token), Body::empty()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["processed"], 3);
    assert_eq!(body["data"]["remaining"], 0);
    assert_eq!(yard.number("SELECT SUM(turns)::BIGINT FROM bots").await, 3);
    let (_, body) = ask(&app, PROCESS, Some(&token), Body::empty()).await;
    assert_eq!(body["data"]["processed"], 0, "nobody is due any more");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_body_is_refused() {
    let yard = Yard::create().await;
    let app = build_router_with(Some(yard.db.database()));
    let token = service_token("bot.process");
    let (status, _) = ask(
        &app,
        PROCESS,
        Some(&token),
        Body::from(vec![b' '; MAX_BODY_BYTES]),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let large = vec![b' '; MAX_BODY_BYTES + 1];
    let told = Request::post("/api/admin/bots/process-all")
        .header("content-length", large.len())
        .body(Body::from(large.clone()))
        .unwrap();
    let answer = app.clone().oneshot(told).await.unwrap();
    assert_eq!(answer.status(), StatusCode::PAYLOAD_TOO_LARGE);
    // Without its length it is counted on the way.
    let chunks = large
        .chunks(65_536)
        .map(|chunk| Ok::<_, std::io::Error>(chunk.to_vec()))
        .collect::<Vec<_>>();
    let streamed = Body::wrap_stream(futures_util::stream::iter(chunks));
    let (status, _) = ask(&app, PROCESS, Some(&token), streamed).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_database_the_answer_is_503() {
    let token = service_token("bot.process");
    let gone = Database::from_database_url("postgres://nobody:x@127.0.0.1:1/none").unwrap();
    for database in [None, Some(gone)] {
        let app = build_router_with(database);
        for (route, token) in [("GET /ready", None), (PROCESS, Some(token.as_str()))] {
            let (status, body) = ask(&app, route, token, Body::empty()).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{route}");
            assert_eq!(body["success"], false);
        }
        let (status, _) = ask(&app, "GET /health", None, Body::empty()).await;
        assert_eq!(status, StatusCode::OK, "the process itself is well");
    }
}
