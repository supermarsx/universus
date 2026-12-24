//! Analytics from the API to the usage numbers, with a real message broker that
//! runs, stops, hangs and comes back.

#[path = "../../app-analytics-worker/tests/support/broker.rs"]
mod broker;
#[path = "support/signed_in.rs"]
mod signed_in;

use std::time::{Duration, Instant};

use app_analytics_worker::{run, ConsumerConfig, WorkerMetrics};
use axum::http::StatusCode;
use broker::TestBroker;
use platform_db::{ConsentStatus, ConsentUpdate, ANALYTICS_CONSENT_PURPOSE, ANALYTICS_QUEUE_NAME};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};

const EVENTS: &str = "/api/analytics/events";

async fn consent(db: &TestDatabase, user_id: i32, status: ConsentStatus) {
    db.database()
        .set_privacy_consent(ConsentUpdate {
            universe_id: 1,
            user_id,
            purpose: ANALYTICS_CONSENT_PURPOSE.to_string(),
            channel: "all".to_string(),
            status,
            lawful_basis: "consent".to_string(),
            policy_version: "privacy-v1".to_string(),
            proof_digest: (status == ConsentStatus::Granted).then_some([7; 32]),
            expires_at_unix: None,
            changed_by_user_id: user_id,
            actor_type: "user".to_string(),
        })
        .await
        .unwrap();
}

async fn track(app: &axum::Router, player: &Actor) -> (StatusCode, Value) {
    let event = json!({
        "eventType": "page_view", "sessionId": "ignored", "properties": { "path": "/fleet/12" }
    });
    let (status, body) = call(app, "POST", EVENTS, player, Some(event)).await;
    (status, body["data"].clone())
}

/// Others who looked at one page each: staff see no figure about fewer than
/// five people (ANA-003).
const OTHERS: u64 = 4;

/// The stored events of the player, also those without a pseudonym. How staff
/// see them is tested where the statistics are, in the admin API.
async fn total(db: &TestDatabase) -> u64 {
    let events: i64 = db
        .client()
        .await
        .query_one("SELECT COUNT(*) FROM analytics_events", &[])
        .await
        .unwrap()
        .get(0);
    events as u64 - OTHERS
}

/// One test, because it sets `MESSAGE_BROKER_URL` for the process.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn events_reach_the_usage_numbers_with_and_without_the_broker() {
    let queued = (
        StatusCode::ACCEPTED,
        json!({ "status": "queued", "recorded": false }),
    );
    let stored = (
        StatusCode::OK,
        json!({ "status": "stored", "recorded": true }),
    );
    let refused = (
        StatusCode::OK,
        json!({ "status": "consent_required", "recorded": false }),
    );

    let db = TestDatabase::create().await;
    let player = sign_in(&db, "Player", "player").await;

    // No broker configured: straight to the database.
    let app = router(&db);
    for number in 0..OTHERS {
        let other = sign_in(&db, &format!("Other{number}"), "player").await;
        consent(&db, other.id, ConsentStatus::Granted).await;
        assert_eq!(track(&app, &other).await, stored);
    }
    assert_eq!(track(&app, &player).await, refused);
    assert_eq!(total(&db).await, 0);
    consent(&db, player.id, ConsentStatus::Granted).await;
    assert_eq!(track(&app, &player).await, stored);
    assert_eq!(total(&db).await, 1);

    let broker = TestBroker::start().await;
    std::env::set_var("MESSAGE_BROKER_URL", broker.url());
    let app = router(&db);

    // Broker up, no worker yet: accepted, but not claimed to be recorded.
    for _ in 0..3 {
        assert_eq!(track(&app, &player).await, queued);
    }
    assert_eq!(broker.waiting(ANALYTICS_QUEUE_NAME).await, 3);
    assert_eq!(total(&db).await, 1);

    // Broker down: every event is stored at once.
    broker.go_down().await;
    for _ in 0..3 {
        assert_eq!(track(&app, &player).await, stored);
    }
    assert_eq!(total(&db).await, 4);

    // Broker and database down: an error, not a success.
    let client = db.client().await;
    client
        .batch_execute("ALTER TABLE analytics_events RENAME TO analytics_events_away")
        .await
        .unwrap();
    assert_eq!(
        track(&app, &player).await,
        (StatusCode::SERVICE_UNAVAILABLE, Value::Null)
    );
    client
        .batch_execute("ALTER TABLE analytics_events_away RENAME TO analytics_events")
        .await
        .unwrap();

    // Broker back: the gateway uses it again without a restart, and the three
    // events from before are still there.
    broker.come_back().await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut direct = 0;
    while track(&app, &player).await != queued {
        direct += 1;
        assert!(Instant::now() < deadline, "the gateway did not reconnect");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(broker.waiting(ANALYTICS_QUEUE_NAME).await, 4);

    // Broker hangs: only the first request waits for it. That event was sent
    // and also stored, so it exists twice until the worker sees it.
    broker.freeze();
    let hung = Instant::now();
    let started = Instant::now();
    assert_eq!(track(&app, &player).await, stored);
    let first = started.elapsed();
    let started = Instant::now();
    assert_eq!(track(&app, &player).await, stored);
    let second = started.elapsed();
    broker.thaw();
    assert!(first < Duration::from_secs(4), "{first:?}");
    assert!(second < Duration::from_secs(1), "{second:?}");
    let stored_directly = 1 + 3 + direct + 2;
    assert_eq!(total(&db).await, stored_directly);
    // What the alert BrokerTakesNothing looks at: all of these but the first, which
    // knew of no broker, and the one that the database did not take either.
    let metrics = platform_observability::metrics::render(&[]);
    let line = format!("universus_analytics_direct_total {stored_directly}\n");
    assert!(metrics.contains(&line), "{metrics}");

    // The worker adds what was queued, each event once.
    let config = ConsumerConfig {
        broker_url: broker.url(),
        queue_name: ANALYTICS_QUEUE_NAME.to_string(),
        batch_size: 100,
        batch_wait: Duration::from_millis(200),
        retry_initial: Duration::from_millis(100),
        retry_max: Duration::from_secs(1),
        realtime_url: None,
    };
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let database = db.database();
    let worker = tokio::spawn(async move {
        let metrics = WorkerMetrics::default();
        run(&config, &database, &metrics, stopped).await;
        metrics.to_string()
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    while total(&db).await < stored_directly + 4 {
        assert!(Instant::now() < deadline, "the worker stored too little");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Time for a wrong extra row to appear.
    tokio::time::sleep(Duration::from_secs(1)).await;
    stop.send(true).unwrap();
    let metrics = worker.await.unwrap();
    assert_eq!(
        metrics,
        "stored=4 duplicates=1 refused=0 invalid=0 store_failures=0"
    );
    assert_eq!(total(&db).await, stored_directly + 4);
    assert_eq!(broker.waiting(ANALYTICS_QUEUE_NAME).await, 0);

    // The queue disappears while the connection stays: the broker would confirm
    // and drop the event.
    // First the pause after the hanging broker has to be over. The gateway leaves it
    // alone for five seconds, and the worker above may have taken longer than that.
    let answer = track(&app, &player).await;
    let since = hung.elapsed();
    if since < Duration::from_secs(5) {
        assert_eq!(answer, stored, "{since:?} after the broker hung");
    } else {
        assert!(
            answer == stored || answer == queued,
            "{answer:?} after {since:?}"
        );
    }
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(track(&app, &player).await, queued);
    let (connection, channel) = broker.channel().await;
    channel
        .queue_delete(ANALYTICS_QUEUE_NAME.into(), Default::default())
        .await
        .unwrap();
    connection.close(200, "".into()).await.unwrap();
    assert_eq!(track(&app, &player).await, stored);

    // Withdrawn: neither queued nor stored.
    consent(&db, player.id, ConsentStatus::Withdrawn).await;
    let before = total(&db).await;
    assert_eq!(track(&app, &player).await, refused);
    assert_eq!(total(&db).await, before);
}
