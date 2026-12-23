//! What the anti-cheat rule about hidden programs learns from requests (ANT-005).

#[path = "support/signed_in.rs"]
mod signed_in;

use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::providers::SignInProviders;
use app_api_gateway::rate_limit::RateLimits;
use app_api_gateway::request_counts::RequestCounter;
use app_api_gateway::routes::build_router_with_counter;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use platform_testkit::TestDatabase;
use serde_json::json;
use signed_in::{call, sign_in, Actor};
use tokio_postgres::Client;
use tower::ServiceExt;

async fn counts(client: &Client, actor: &Actor) -> Option<(i64, i32, i32, i64, i64)> {
    client
        .query_opt(
            "SELECT orders, ordered, opened, prompt, malformed FROM antiabuse_request_days
             WHERE user_id = $1",
            &[&actor.id],
        )
        .await
        .unwrap()
        .map(|row| (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4)))
}

#[tokio::test(flavor = "multi_thread")]
async fn orders_and_pages_are_counted_by_day_and_nothing_waits_for_it() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let counter = RequestCounter::default();
    let database = db.database();
    let app = build_router_with_counter(
        "app-api-gateway",
        Some(database.clone()),
        AccountRepository::from_environment(Some(database)),
        SignInProviders::shared(),
        RateLimits::from_environment(),
        counter.clone(),
    );
    let program = sign_in(&db, "program", "player").await;
    let person = sign_in(&db, "person", "player").await;
    let restricted = sign_in(&db, "restricted", "player").await;
    let research = json!({"technologyType": "energy_technology"});

    // Never opens a page, and sends what no page sends.
    for _ in 0..2 {
        call(
            &app,
            "POST",
            "/api/research/start",
            &program,
            Some(research.clone()),
        )
        .await;
    }
    let nonsense = Request::builder()
        .method("POST")
        .uri("/api/fleet/send")
        .header(header::AUTHORIZATION, format!("Bearer {}", program.token))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{\"mission\": 7}"))
        .unwrap();
    let refused = app.clone().oneshot(nonsense).await.unwrap();
    assert!(refused.status().is_client_error(), "{}", refused.status());

    // Loads the page, once clicks too fast for a person, and once takes its time.
    let page = "/api/research";
    assert_eq!(
        call(&app, "GET", page, &person, None).await.0,
        StatusCode::OK
    );
    call(
        &app,
        "POST",
        "/api/research/start",
        &person,
        Some(research.clone()),
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    call(
        &app,
        "POST",
        "/api/research/start",
        &person,
        Some(research.clone()),
    )
    .await;

    call(&app, "GET", page, &restricted, None).await;
    client
        .execute(
            "UPDATE users SET privacy_restriction_active = TRUE WHERE id = $1",
            &[&restricted.id],
        )
        .await
        .unwrap();
    assert_eq!(counts(&client, &person).await, None, "only on the side");

    // The database is away for a moment: nothing is lost, and nobody noticed.
    client
        .batch_execute("ALTER TABLE antiabuse_request_days RENAME TO away")
        .await
        .unwrap();
    counter.write_down().await;
    client
        .batch_execute("ALTER TABLE away RENAME TO antiabuse_request_days")
        .await
        .unwrap();
    counter.write_down().await;
    assert_eq!(counts(&client, &program).await, Some((2, 4, 0, 0, 1)));
    assert_eq!(counts(&client, &person).await, Some((2, 4, 4, 1, 0)));
    assert_eq!(counts(&client, &restricted).await, None);

    call(&app, "POST", "/api/research/start", &person, Some(research)).await;
    counter.write_down().await;
    assert_eq!(counts(&client, &person).await, Some((3, 4, 4, 1, 0)));
}
