//! Analytics events on the migrated schema.

use platform_db::{
    AccountCreateInput, AnalyticsEvent, AnalyticsStoreResult, ConsentStatus, ConsentUpdate,
    Database, StaffError, StaffScope, ANALYTICS_CONSENT_PURPOSE,
};
use platform_testkit::TestDatabase;
use serde_json::json;

async fn player(database: &Database, name: &str) -> i32 {
    database
        .register_account_with_starting_state(AccountCreateInput {
            username: name.to_string(),
            email: format!("{name}@example.com"),
            password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
        })
        .await
        .unwrap()
        .id
        .parse()
        .unwrap()
}

async fn consent(database: &Database, user_id: i32, purpose: &str, status: ConsentStatus) {
    database
        .set_privacy_consent(ConsentUpdate {
            universe_id: 1,
            user_id,
            purpose: purpose.to_string(),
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

fn page_view(user_id: i32) -> AnalyticsEvent {
    AnalyticsEvent::new(
        1,
        user_id,
        "page_view",
        Some(&json!({ "path": "/fleet/9" })),
    )
    .unwrap()
}

fn result(stored: u64, duplicates: u64, refused: u64) -> AnalyticsStoreResult {
    AnalyticsStoreResult {
        stored,
        duplicates,
        refused,
    }
}

async fn stored(db: &TestDatabase) -> i64 {
    db.client()
        .await
        .query_one("SELECT COUNT(*) FROM analytics_events", &[])
        .await
        .unwrap()
        .get(0)
}

#[tokio::test]
async fn events_are_stored_once_and_counted() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let one = player(&database, "One").await;
    let two = player(&database, "Two").await;
    for user_id in [one, two] {
        consent(
            &database,
            user_id,
            ANALYTICS_CONSENT_PURPOSE,
            ConsentStatus::Granted,
        )
        .await;
    }
    assert_eq!(database.analytics_consent(one).await.unwrap(), Some(1));

    let start = AnalyticsEvent::new(1, two, "session_start", None).unwrap();
    let batch = [page_view(one), page_view(one), start];
    assert_eq!(
        database.store_analytics_events(&batch).await.unwrap(),
        result(3, 0, 0)
    );
    // A redelivery, partly together with something new.
    assert_eq!(
        database
            .store_analytics_events(&[batch[0].clone(), page_view(two)])
            .await
            .unwrap(),
        result(1, 1, 0)
    );
    // The same event twice in one batch.
    let twice = page_view(one);
    assert_eq!(
        database
            .store_analytics_events(&[twice.clone(), twice])
            .await
            .unwrap(),
        result(1, 1, 0)
    );

    assert_eq!(stored(&db).await, 5);
    // Two people are too few for any figure (ANA-003).
    // The figure of a day, from the most recent one.
    let active = |days: i32| {
        let database = database.clone();
        async move {
            let everywhere = StaffScope::Everywhere;
            let figures = database.player_analytics(&everywhere, days).await.unwrap();
            assert_eq!(figures.days.len(), days as usize);
            let days = figures.days.iter().rev();
            days.map(|day| day.active).collect::<Vec<_>>()
        }
    };
    assert_eq!(active(2).await, [None, None]);

    for name in ["Three", "Four", "Five"] {
        let more = player(&database, name).await;
        consent(
            &database,
            more,
            ANALYTICS_CONSENT_PURPOSE,
            ConsentStatus::Granted,
        )
        .await;
        database
            .store_analytics_events(&[page_view(more)])
            .await
            .unwrap();
    }
    // Five people with eight events.
    assert_eq!(active(2).await, [Some(5), None]);

    // A visit of the day before by one person is in no figure, however many
    // days are asked for.
    db.client()
        .await
        .batch_execute(&format!(
            "INSERT INTO analytics_events (event_id, user_id, event_type, created_at)
             VALUES (gen_random_uuid(), {one}, 'page_view', now() - INTERVAL '1 day')"
        ))
        .await
        .unwrap();
    assert_eq!(stored(&db).await, 9);
    for days in [1, 2, 7] {
        let days = active(days).await;
        assert_eq!(days[0], Some(5));
        assert!(days[1..].iter().all(Option::is_none), "{days:?}");
    }

    let row = db
        .client()
        .await
        .query_one(
            "SELECT event_properties, session_id::TEXT, user_agent, host(ip_address)
             FROM analytics_events WHERE event_id::TEXT = $1",
            &[&batch[0].event_id()],
        )
        .await
        .unwrap();
    assert_eq!(
        row.get::<_, serde_json::Value>(0),
        json!({ "path": "/fleet" })
    );
    for column in 1..=3 {
        assert_eq!(row.get::<_, Option<String>>(column), None);
    }

    for days in [0, -1, 185] {
        let refused = database.player_analytics(&StaffScope::Everywhere, days);
        assert!(matches!(refused.await, Err(StaffError::Invalid(_))));
    }
}

#[tokio::test]
async fn nothing_is_stored_without_current_consent() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let client = db.client().await;
    let user_id = player(&database, "Player").await;
    let refused = || async {
        assert_eq!(database.analytics_consent(user_id).await.unwrap(), None);
        assert_eq!(
            database
                .store_analytics_events(&[page_view(user_id)])
                .await
                .unwrap(),
            result(0, 0, 1)
        );
    };

    refused().await;
    consent(&database, user_id, "marketing", ConsentStatus::Granted).await;
    refused().await;
    consent(
        &database,
        user_id,
        ANALYTICS_CONSENT_PURPOSE,
        ConsentStatus::Denied,
    )
    .await;
    refused().await;

    consent(
        &database,
        user_id,
        ANALYTICS_CONSENT_PURPOSE,
        ConsentStatus::Granted,
    )
    .await;
    assert_eq!(database.analytics_consent(user_id).await.unwrap(), Some(1));
    for column in ["privacy_restriction_active", "privacy_erasure_pending"] {
        for (value, allowed) in [(true, false), (false, true)] {
            client
                .execute(&format!("UPDATE users SET {column} = {value}"), &[])
                .await
                .unwrap();
            assert_eq!(
                database.analytics_consent(user_id).await.unwrap().is_some(),
                allowed,
                "{column}"
            );
            if !allowed {
                refused().await;
            }
        }
    }

    // Another universe, and an account that does not exist.
    for event in [
        AnalyticsEvent::new(2, user_id, "page_view", None).unwrap(),
        AnalyticsEvent::new(1, i32::MAX, "page_view", None).unwrap(),
    ] {
        assert_eq!(
            database.store_analytics_events(&[event]).await.unwrap(),
            result(0, 0, 1)
        );
    }

    client
        .execute(
            "UPDATE privacy_consents SET expires_at = now() - INTERVAL '1 second'
             WHERE purpose = 'analytics'",
            &[],
        )
        .await
        .unwrap();
    refused().await;
}

#[tokio::test]
async fn withdrawal_detaches_what_was_collected() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let user_id = player(&database, "Player").await;
    let other = player(&database, "Other").await;
    for id in [user_id, other] {
        consent(
            &database,
            id,
            ANALYTICS_CONSENT_PURPOSE,
            ConsentStatus::Granted,
        )
        .await;
    }
    let waiting = page_view(user_id);
    database
        .store_analytics_events(&[page_view(user_id), page_view(other)])
        .await
        .unwrap();

    consent(
        &database,
        user_id,
        ANALYTICS_CONSENT_PURPOSE,
        ConsentStatus::Withdrawn,
    )
    .await;
    // It was in the queue when the player withdrew.
    assert_eq!(
        database.store_analytics_events(&[waiting]).await.unwrap(),
        result(0, 0, 1)
    );
    let rows = db
        .client()
        .await
        .query(
            // The event itself names nobody (ANA-003).
            "SELECT people.user_id, event_properties::TEXT, events.user_id IS NULL AS nameless
             FROM analytics_events AS events
             LEFT JOIN analytics_pseudonyms AS people USING (pseudonym) ORDER BY events.id",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.get::<_, bool>(2)));
    assert_eq!(rows[0].get::<_, Option<i32>>(0), None);
    assert_eq!(rows[0].get::<_, &str>(1), "{}");
    assert_eq!(rows[1].get::<_, Option<i32>>(0), Some(other));
}

/// PRV-014: a hold keeps the records of the account, whatever the player does.
#[tokio::test]
async fn withdrawal_leaves_the_records_of_a_held_account() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let user_id = player(&database, "Player").await;
    consent(
        &database,
        user_id,
        ANALYTICS_CONSENT_PURPOSE,
        ConsentStatus::Granted,
    )
    .await;
    database
        .store_analytics_events(&[page_view(user_id)])
        .await
        .unwrap();
    // Only the state matters here, not how administrators reach it.
    db.client()
        .await
        .batch_execute(&format!(
            "SET session_replication_role = replica;
             INSERT INTO gdpr_requests
                (user_id, universe_id, request_type, idempotency_key, legal_hold_active,
                 legal_hold_at, legal_hold_by_admin_id, legal_hold_reason_code,
                 retention_until, due_at)
             VALUES ({user_id}, 1, 'erasure', 'hold-test', TRUE, now(), {user_id}, 'dispute',
                     now() + INTERVAL '1 year', now() + INTERVAL '1 month');"
        ))
        .await
        .unwrap();
    consent(
        &database,
        user_id,
        ANALYTICS_CONSENT_PURPOSE,
        ConsentStatus::Withdrawn,
    )
    .await;
    let kept: i64 = db
        .client()
        .await
        .query_one(
            "SELECT COUNT(*) FROM analytics_events
             JOIN analytics_pseudonyms AS people USING (pseudonym) WHERE people.user_id = $1",
            &[&user_id],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(kept, 1);
    assert_eq!(
        database
            .store_analytics_events(&[page_view(user_id)])
            .await
            .unwrap(),
        result(0, 0, 1),
        "nothing new is collected"
    );
}

/// The insert and the withdrawal meet on the consent row: whichever commits
/// second sees the other.
#[tokio::test]
async fn an_insert_waits_for_a_withdrawal_in_progress() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let user_id = player(&database, "Player").await;
    consent(
        &database,
        user_id,
        ANALYTICS_CONSENT_PURPOSE,
        ConsentStatus::Granted,
    )
    .await;

    let mut client = db.client().await;
    let withdrawal = client.transaction().await.unwrap();
    withdrawal
        .execute(
            "UPDATE privacy_consents SET status = 'withdrawn' WHERE purpose = 'analytics'",
            &[],
        )
        .await
        .unwrap();
    let insert = tokio::spawn({
        let database = database.clone();
        async move { database.store_analytics_events(&[page_view(user_id)]).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!insert.is_finished());
    withdrawal.commit().await.unwrap();
    assert_eq!(insert.await.unwrap().unwrap(), result(0, 0, 1));
}

#[tokio::test]
async fn an_unreachable_database_is_an_error() {
    let database = Database::from_database_url("postgres://nobody:none@127.0.0.1:1/none").unwrap();
    assert!(database.analytics_consent(1).await.is_err());
    let figures = database.player_analytics(&StaffScope::Everywhere, 7).await;
    assert!(matches!(
        figures,
        Err(StaffError::Busy(_) | StaffError::Database(_))
    ));
    assert!(database
        .store_analytics_events(&[page_view(1)])
        .await
        .is_err());
}

const OLD_COLUMNS: &str = "ALTER TABLE analytics_events ADD COLUMN IF NOT EXISTS properties JSONB;
    UPDATE analytics_events SET properties = event_properties WHERE properties IS NULL;";

const OLD_TABLE: &str = "CREATE TABLE analytics_events (
        id BIGSERIAL PRIMARY KEY, event_type TEXT NOT NULL, session_id TEXT,
        properties JSONB, event_properties JSONB, user_id BIGINT, user_agent TEXT,
        ip_address TEXT, created_at TIMESTAMPTZ NOT NULL DEFAULT now());
    INSERT INTO analytics_events (event_type, session_id, properties, user_id, ip_address)
    VALUES ('page_view', 'sess-1', '{\"a\": 1}', 999, 'unknown');";

#[tokio::test]
async fn migration_109_gives_databases_of_older_binaries_the_fresh_schema() {
    let fresh = TestDatabase::create().await;

    let altered = TestDatabase::create_empty().await;
    altered.migrate_through(102).await;
    altered
        .client()
        .await
        .batch_execute(&format!(
            "INSERT INTO users (username, email, password_hash)
             VALUES ('Old', 'old@example.com', 'x');
             INSERT INTO analytics_events (user_id, event_type, event_properties)
             SELECT id, 'old', '{{\"a\": 1}}' FROM users WHERE username = 'Old'; {OLD_COLUMNS}"
        ))
        .await
        .unwrap();
    altered.migrate().await;
    assert_eq!(shape(&altered).await, shape(&fresh).await);

    let created = TestDatabase::create_empty().await;
    created
        .client()
        .await
        .batch_execute(OLD_TABLE)
        .await
        .unwrap();
    created.migrate().await;
    assert_eq!(shape(&created).await, shape(&fresh).await);

    for db in [altered, created] {
        let kept: i64 = db
            .client()
            .await
            .query_one("SELECT COUNT(*) FROM analytics_events", &[])
            .await
            .unwrap()
            .get(0);
        assert_eq!(kept, 1);
    }
}

async fn shape(db: &TestDatabase) -> Vec<String> {
    db.client()
        .await
        .query(
            "SELECT column_name || ' ' || data_type || ' '
                    || COALESCE(character_maximum_length, 0) || ' ' || is_nullable || ' '
                    || COALESCE(column_default, '') AS line
             FROM information_schema.columns WHERE table_name = 'analytics_events'
             UNION ALL
             SELECT indexdef FROM pg_indexes WHERE tablename = 'analytics_events'
             UNION ALL
             SELECT conname || ' ' || pg_get_constraintdef(oid) FROM pg_constraint
             WHERE conrelid = 'analytics_events'::regclass
             ORDER BY 1",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}
