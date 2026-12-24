//! The worker against a real message broker and a real PostgreSQL.

#[path = "support/broker.rs"]
mod broker;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use app_analytics_worker::{run, ConsumerConfig, WorkerMetrics};
use broker::TestBroker;
use futures_util::StreamExt;
use lapin::options::BasicConsumeOptions;
use lapin::types::FieldTable;
use platform_db::{
    AccountCreateInput, AnalyticsEvent, ConsentStatus, ConsentUpdate, Database,
    ANALYTICS_CONSENT_PURPOSE,
};
use platform_testkit::TestDatabase;
use tokio::sync::watch;
use tokio::task::JoinHandle;

const QUEUE: &str = "analytics_events";

async fn consenting_player(database: &Database) -> i32 {
    let user_id = database
        .register_account_with_starting_state(AccountCreateInput {
            username: "Player".to_string(),
            email: "player@example.com".to_string(),
            password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
        })
        .await
        .unwrap()
        .id
        .parse()
        .unwrap();
    database
        .set_privacy_consent(ConsentUpdate {
            universe_id: 1,
            user_id,
            purpose: ANALYTICS_CONSENT_PURPOSE.to_string(),
            channel: "all".to_string(),
            status: ConsentStatus::Granted,
            lawful_basis: "consent".to_string(),
            policy_version: "privacy-v1".to_string(),
            proof_digest: Some([7; 32]),
            expires_at_unix: None,
            changed_by_user_id: user_id,
            actor_type: "user".to_string(),
        })
        .await
        .unwrap();
    user_id
}

fn events(user_id: i32, count: usize) -> Vec<Vec<u8>> {
    (0..count)
        .map(|_| {
            AnalyticsEvent::new(1, user_id, "session_start", None)
                .unwrap()
                .to_message()
        })
        .collect()
}

struct Worker {
    metrics: Arc<WorkerMetrics>,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Worker {
    fn start(broker: &TestBroker, database: Database) -> Self {
        let config = ConsumerConfig {
            broker_url: broker.url(),
            queue_name: QUEUE.to_string(),
            batch_size: 10,
            batch_wait: Duration::from_millis(200),
            retry_initial: Duration::from_millis(100),
            retry_max: Duration::from_secs(1),
            realtime_url: None,
        };
        let metrics = Arc::new(WorkerMetrics::default());
        let (stop, stopped) = watch::channel(false);
        let task = tokio::spawn({
            let metrics = metrics.clone();
            async move { run(&config, &database, &metrics, stopped).await }
        });
        Self {
            metrics,
            stop,
            task,
        }
    }

    async fn wait_for(&self, what: &str, counter: &AtomicU64, expected: u64) {
        let waited = tokio::time::timeout(Duration::from_secs(60), async {
            while counter.load(Ordering::Relaxed) < expected {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        assert!(
            waited.is_ok(),
            "{what} did not reach {expected}: {}",
            self.metrics
        );
        assert_eq!(counter.load(Ordering::Relaxed), expected, "{what}");
    }

    async fn stop(self) {
        self.stop.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(15), self.task)
            .await
            .expect("the worker stops")
            .unwrap();
    }
}

async fn stored_rows(db: &TestDatabase) -> i64 {
    db.client()
        .await
        .query_one("SELECT COUNT(*) FROM analytics_events", &[])
        .await
        .unwrap()
        .get(0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queued_events_survive_faults_and_are_stored_once() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let user_id = consenting_player(&database).await;
    let broker = TestBroker::start().await;

    // Published before any worker runs: more than one batch, with rubbish in
    // the middle and an event of somebody who never consented.
    let first = events(user_id, 25);
    let mut mixed = first.clone();
    mixed.insert(3, b"not json".to_vec());
    mixed.insert(
        12,
        br#"{"eventType":"page_view","ipAddress":"192.0.2.1"}"#.to_vec(),
    );
    mixed.extend(events(i32::MAX, 1));
    broker.publish(QUEUE, &mixed).await;
    let worker = Worker::start(&broker, database.clone());
    worker.wait_for("stored", &worker.metrics.stored, 25).await;
    worker.wait_for("invalid", &worker.metrics.invalid, 2).await;
    worker.wait_for("refused", &worker.metrics.refused, 1).await;

    // The same messages again.
    broker.publish(QUEUE, &first).await;
    worker
        .wait_for("duplicates", &worker.metrics.duplicates, 25)
        .await;
    assert_eq!(stored_rows(&db).await, 25);

    // The database fails for a while: nothing is lost, nothing acknowledged.
    let client = db.client().await;
    client
        .batch_execute("ALTER TABLE analytics_events RENAME TO analytics_events_away")
        .await
        .unwrap();
    broker.publish(QUEUE, &events(user_id, 5)).await;
    let failures = &worker.metrics.store_failures;
    tokio::time::timeout(Duration::from_secs(30), async {
        while failures.load(Ordering::Relaxed) < 3 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the worker tries again");
    client
        .batch_execute("ALTER TABLE analytics_events_away RENAME TO analytics_events")
        .await
        .unwrap();
    worker.wait_for("stored", &worker.metrics.stored, 30).await;

    // The broker restarts: the worker reconnects by itself.
    broker.go_down().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    broker.come_back().await;
    broker.publish(QUEUE, &events(user_id, 5)).await;
    worker.wait_for("stored", &worker.metrics.stored, 35).await;
    worker.stop().await;
    assert_eq!(broker.waiting(QUEUE).await, 0);
    assert_eq!(stored_rows(&db).await, 35);

    // Messages without a worker survive a restart of the broker.
    broker.publish(QUEUE, &events(user_id, 5)).await;
    broker.go_down().await;
    broker.come_back().await;
    assert_eq!(broker.waiting(QUEUE).await, 5);

    // A worker that dies between the commit and the acknowledgement: the
    // broker delivers all five again.
    {
        let (connection, channel) = broker.channel().await;
        let mut consumer = channel
            .basic_consume(
                QUEUE.into(),
                "".into(),
                BasicConsumeOptions::default(),
                FieldTable::default(),
            )
            .await
            .unwrap();
        for _ in 0..5 {
            let delivery = consumer.next().await.unwrap().unwrap();
            let event = AnalyticsEvent::from_message(&delivery.data).unwrap();
            assert_eq!(
                database
                    .store_analytics_events(&[event])
                    .await
                    .unwrap()
                    .stored,
                1
            );
        }
        connection.close(200, "".into()).await.unwrap();
    }
    let worker = Worker::start(&broker, database);
    worker
        .wait_for("duplicates", &worker.metrics.duplicates, 5)
        .await;
    worker.stop().await;
    assert_eq!(broker.waiting(QUEUE).await, 0);
    assert_eq!(stored_rows(&db).await, 40);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_stopped_while_the_database_is_down_leaves_the_events_queued() {
    let db = TestDatabase::create().await;
    let user_id = consenting_player(&db.database()).await;
    let broker = TestBroker::start().await;
    broker.publish(QUEUE, &events(user_id, 4)).await;

    let unreachable =
        Database::from_database_url("postgres://nobody:none@127.0.0.1:1/none").unwrap();
    let worker = Worker::start(&broker, unreachable);
    worker
        .wait_for("store_failures", &worker.metrics.store_failures, 1)
        .await;
    worker.stop().await;
    assert_eq!(broker.waiting(QUEUE).await, 4);

    let worker = Worker::start(&broker, db.database());
    worker.wait_for("stored", &worker.metrics.stored, 4).await;
    worker.stop().await;
}
