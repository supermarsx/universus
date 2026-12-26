//! Anonymous totals and account-linked analytics are independent.
#[path = "support/signed_in.rs"]
mod signed_in;

use axum::http::StatusCode;
use platform_db::StaffScope;
use platform_testkit::TestDatabase;
use serde_json::json;
use signed_in::{call, router, sign_in};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn anonymous_pages_respect_prior_choices_and_never_create_events() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Alice", "player").await;
    let post = |body| call(&app, "POST", "/api/analytics/events", &player, Some(body));
    let view = || {
        post(json!({"aggregateOnly":true,"eventType":"page_view","properties":{"page":"fleet"}}))
    };
    let choices = || call(&app, "GET", "/api/privacy/consents", &player, None);
    let (status, initial) = choices().await;
    assert_eq!(status, StatusCode::OK, "{initial}");
    assert_eq!(initial["data"]["pageCountsEnabled"], true);
    let choose = |purpose: &str, status: &str, version: i64| {
        call(
            &app,
            "PUT",
            "/api/privacy/consents/all",
            &player,
            Some(json!({
                "purpose":purpose,"status":status,"expectedVersion":version,
                "confirmed":status=="granted","policyVersion":initial["data"]["currentPolicyVersion"]
            })),
        )
    };
    for prop in [
        json!({"page":"player"}),
        json!({"page":"account"}),
        json!({"page":"privacy"}),
        json!({"page":"fleet?name=Alice"}),
        json!({"page":"fleet","id":9}),
    ] {
        assert_eq!(
            post(json!({"eventType":"page_view","aggregateOnly":true,"properties":prop}))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }
    let (a, b) = tokio::join!(view(), view());
    for answer in [a, b] {
        assert_eq!(answer.1["data"]["status"], "counted", "{answer:?}");
    }
    assert!(db
        .database()
        .list_privacy_consents_for_owner(1, player.id)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(choose("analytics", "denied", 0).await.0, StatusCode::OK);
    assert_eq!(view().await.1["data"]["recorded"], false);
    assert_eq!(choices().await.1["data"]["pageCountsEnabled"], false);
    assert_eq!(choose("page_counts", "granted", 0).await.0, StatusCode::OK);
    assert_eq!(view().await.1["data"]["recorded"], true);
    assert_eq!(
        post(json!({"eventType":"session_start"})).await.1["data"]["status"],
        "consent_required"
    );
    assert_eq!(choose("analytics", "granted", 1).await.0, StatusCode::OK);
    db.client().await.execute(
        "UPDATE privacy_consents SET expires_at = now() WHERE user_id = $1 AND purpose = 'analytics'",
        &[&player.id],
    ).await.unwrap();
    assert_eq!(view().await.1["data"]["recorded"], false);
    assert_eq!(choose("analytics", "withdrawn", 3).await.0, StatusCode::OK);
    assert_eq!(view().await.1["data"]["recorded"], false);
    assert_eq!(choose("page_counts", "granted", 1).await.0, StatusCode::OK);
    assert_eq!(view().await.1["data"]["recorded"], true);
    assert_eq!(
        choose("page_counts", "withdrawn", 2).await.0,
        StatusCode::OK
    );
    assert_eq!(view().await.1["data"]["recorded"], false);
    let database = db.database();
    let figures = database
        .player_analytics(&StaffScope::Universes(vec![1]), 30)
        .await
        .unwrap();
    assert_eq!(figures.page_views, vec![("fleet".into(), 4)]);
    assert!(database
        .player_analytics(&StaffScope::Universes(vec![2]), 30)
        .await
        .unwrap()
        .page_views
        .is_empty());
    let totals: i64 = db.client().await.query_one(
        "SELECT (SELECT COUNT(*) FROM analytics_events) + (SELECT COUNT(*) FROM analytics_pseudonyms)",
        &[],
    ).await.unwrap().get(0);
    assert_eq!(totals, 0);
}
