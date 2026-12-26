//! Storage invariants independent of browser and authenticator implementation.
use platform_db::{AuthSessionError, Database};
use platform_testkit::TestDatabase;
use serde_json::json;

async fn fixture() -> TestDatabase {
    let site = TestDatabase::create().await;
    site.client().await.batch_execute(
        "INSERT INTO users (id, username, email, password_hash, universe_id) VALUES
          (601, 'Ada', 'ada@example.test', '!test!', 1),
          (602, 'Ben', 'ben@example.test', '!test!', 1),
          (603, 'Cyd', 'cyd@example.test', '!test!', 1);
         INSERT INTO auth_second_factors(user_id, secret_key_id, secret_nonce, secret_ciphertext, confirmed_at)
         SELECT id, 'test', decode(repeat('00', 12), 'hex'), decode(repeat('00', 36), 'hex'),
             CASE WHEN id <> 603 THEN now() END FROM users WHERE id IN (601,602,603)"
    ).await.unwrap();
    site
}

async fn registration(db: &Database, user: &str, id: &str) -> String {
    let state = json!({"session":"registered-device"});
    assert!(db
        .save_passkey_challenge(user, id, "register", &state)
        .await
        .unwrap());
    let (taken, marker) = db
        .take_passkey_challenge(user, id, "register")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(taken, state);
    marker
}

#[tokio::test]
async fn passkey_challenges_are_bound_expire_and_are_taken_only_once() {
    let site = fixture().await;
    let db = site.database();
    let sql = site.client().await;
    let state = json!({"session":"abc"});
    assert!(!db
        .save_passkey_challenge("603", "open", "register", &state)
        .await
        .unwrap());
    assert_eq!(
        db.save_passkey_challenge("601", "open", "invalid", &state)
            .await,
        Err(AuthSessionError::InvalidInput)
    );
    assert!(db
        .save_passkey_challenge("601", "open", "register", &state)
        .await
        .unwrap());
    assert!(!db
        .save_passkey_challenge("602", "open", "register", &state)
        .await
        .unwrap());
    for (who, kind) in [("602", "register"), ("601", "login")] {
        assert!(db
            .take_passkey_challenge(who, "open", kind)
            .await
            .unwrap()
            .is_none());
    }
    let take = || db.take_passkey_challenge("601", "open", "register");
    let (one, two) = tokio::join!(take(), take());
    assert_ne!(one.unwrap().is_some(), two.unwrap().is_some());
    assert!(take().await.unwrap().is_none());
    for i in 0..11 {
        assert_eq!(
            db.save_passkey_challenge("601", &format!("try-{i}"), "login", &state)
                .await
                .unwrap(),
            i < 10
        );
    }
    sql.batch_execute("UPDATE auth_passkey_challenges SET expires_at = clock_timestamp() WHERE challenge_id = 'try-0'").await.unwrap();
    assert!(db
        .take_passkey_challenge("601", "try-0", "login")
        .await
        .unwrap()
        .is_none());
    sql.batch_execute("UPDATE users SET auth_epoch = auth_epoch + 1 WHERE id = 601")
        .await
        .unwrap();
    assert!(db
        .take_passkey_challenge("601", "try-1", "login")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn passkeys_are_owned_unique_capped_and_counter_updates_are_atomic() {
    let site = fixture().await;
    let db = site.database();
    let one = registration(&db, "601", "add-1").await;
    let two = registration(&db, "602", "add-2").await;
    let before = json!({"counter":1});
    let after = json!({"counter":2});
    assert!(!db
        .save_passkey("602", "other", "Other", &before, &one)
        .await
        .unwrap());
    assert!(db
        .save_passkey("601", "key", "Phone", &before, &one)
        .await
        .unwrap());
    assert!(!db
        .save_passkey("602", "key", "Stolen", &before, &two)
        .await
        .unwrap());
    assert!(db.passkeys("602").await.unwrap().is_empty());
    assert!(!db
        .update_passkey("602", "key", &before, &after)
        .await
        .unwrap());
    assert!(!db.remove_passkey("602", "key").await.unwrap());
    let update = || db.update_passkey("601", "key", &before, &after);
    let (a, b) = tokio::join!(update(), update());
    assert_ne!(a.unwrap(), b.unwrap());
    let keys = db.passkeys("601").await.unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].name, "Phone");
    assert_eq!(keys[0].credential, after);
    for i in 1..9 {
        assert!(db
            .save_passkey("601", &format!("key-{i}"), "Phone", &before, &one)
            .await
            .unwrap());
    }
    let (a, b) = tokio::join!(
        db.save_passkey("601", "a", "A", &before, &one),
        db.save_passkey("601", "b", "B", &before, &one)
    );
    assert_ne!(a.unwrap(), b.unwrap());
    assert_eq!(db.passkeys("601").await.unwrap().len(), 10);
    assert!(db
        .save_passkey_challenge("601", "login", "login", &before)
        .await
        .unwrap());
    assert!(db.remove_passkey("601", "key").await.unwrap());
    assert!(db
        .take_passkey_challenge("601", "login", "login")
        .await
        .unwrap()
        .is_none());
    assert!(!db
        .update_passkey("601", "key", &after, &before)
        .await
        .unwrap());
}

#[tokio::test]
async fn passkeys_follow_confirmed_totp_across_reset_removal_and_schema_reruns() {
    let site = fixture().await;
    let db = site.database();
    let sql = site.client().await;
    let state = json!({"counter":1});
    let first = registration(&db, "601", "first").await;
    assert!(db
        .save_passkey("601", "key", "Phone", &state, &first)
        .await
        .unwrap());
    sql.batch_execute(include_str!(
        "../../../database/sql/steps/342_auth_passkeys.sql"
    ))
    .await
    .unwrap();
    sql.batch_execute("UPDATE auth_second_factors SET last_used_step = 100 WHERE user_id = 601")
        .await
        .unwrap();
    assert_eq!(db.passkeys("601").await.unwrap().len(), 1);
    for reset in [
        "UPDATE auth_second_factors SET confirmed_at = NULL WHERE user_id = 601",
        "DELETE FROM auth_second_factors WHERE user_id = 601",
    ] {
        assert!(db
            .save_passkey_challenge("601", "pending", "login", &state)
            .await
            .unwrap());
        sql.batch_execute(reset).await.unwrap();
        for table in ["auth_passkeys", "auth_passkey_challenges"] {
            let row = sql
                .query_one(
                    &format!("SELECT count(*) FROM {table} WHERE user_id = 601"),
                    &[],
                )
                .await
                .unwrap();
            assert_eq!(row.get::<_, i64>(0), 0);
        }
        if reset.starts_with("UPDATE") {
            sql.batch_execute("UPDATE auth_second_factors SET confirmed_at = clock_timestamp() WHERE user_id = 601").await.unwrap();
            assert!(!db
                .save_passkey("601", "key", "Phone", &state, &first)
                .await
                .unwrap());
            let next = registration(&db, "601", "next").await;
            assert!(db
                .save_passkey("601", "key", "Phone", &state, &next)
                .await
                .unwrap());
        }
    }
}
