//! Notifications and preferences on the migrated schema.

use platform_db::{
    notify, AccountCreateInput, Database, MarkReadOutcome, NotificationCreateError,
    NotificationInput, NotificationPreferenceChange, NotificationPreferenceError, NotifyError,
    NotifyOutcome,
};
use platform_testkit::TestDatabase;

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

fn fleet_returned(user_id: i32) -> NotificationInput<'static> {
    NotificationInput::new(
        user_id,
        "fleet_returned",
        "Fleet home",
        "Your fleet is back.",
    )
}

fn in_app(enabled: bool) -> NotificationPreferenceChange {
    NotificationPreferenceChange {
        in_app: Some(enabled),
        ..Default::default()
    }
}

#[tokio::test]
async fn notification_survives_a_restart_and_is_marked_read_once() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let owner = player(&database, "Owner").await;
    let other = player(&database, "Other").await;

    let outcome = database
        .create_notification(&NotificationInput {
            reference: Some(("fleet", 17)),
            metadata: Some(serde_json::json!({ "fleetId": 17 })),
            ..fleet_returned(owner)
        })
        .await
        .unwrap();
    let NotifyOutcome::Stored(created) = outcome else {
        panic!("a new player receives every type");
    };
    assert_eq!(created.priority, 2, "default priority of the type");
    assert_eq!(created.category, "fleet");

    // A second pool stands for a restarted service.
    let restarted = db.database();
    let listed = restarted.list_notifications(owner, true, 50).await.unwrap();
    assert_eq!(listed, vec![created.clone()]);
    assert_eq!(restarted.notification_unread_count(owner).await.unwrap(), 1);

    assert_eq!(
        restarted
            .mark_notification_read(other, created.id)
            .await
            .unwrap(),
        MarkReadOutcome::NotFound
    );
    assert_eq!(
        restarted
            .mark_notification_read(owner, created.id)
            .await
            .unwrap(),
        MarkReadOutcome::Marked
    );
    let first = restarted
        .list_notifications(owner, false, 50)
        .await
        .unwrap();
    assert!(first[0].is_read && first[0].read_at_unix.is_some());
    assert_eq!(
        database
            .mark_notification_read(owner, created.id)
            .await
            .unwrap(),
        MarkReadOutcome::AlreadyRead
    );
    assert_eq!(
        database.list_notifications(owner, false, 50).await.unwrap(),
        first,
        "a second read changes nothing"
    );
    assert_eq!(database.notification_unread_count(owner).await.unwrap(), 0);

    for _ in 0..3 {
        database
            .create_notification(&fleet_returned(owner))
            .await
            .unwrap();
    }
    assert_eq!(
        database.mark_all_notifications_read(owner).await.unwrap(),
        3
    );
    assert_eq!(
        database.mark_all_notifications_read(owner).await.unwrap(),
        0
    );
}

#[tokio::test]
async fn notify_belongs_to_the_transaction_of_its_caller() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let owner = player(&database, "Owner").await;
    let mut client = db.client().await;

    let transaction = client.transaction().await.unwrap();
    let stored = notify(&transaction, &fleet_returned(owner)).await.unwrap();
    assert!(matches!(stored, NotifyOutcome::Stored(_)));
    assert_eq!(database.notification_unread_count(owner).await.unwrap(), 0);
    transaction.rollback().await.unwrap();
    assert_eq!(database.notification_unread_count(owner).await.unwrap(), 0);

    // Refusals leave the transaction usable, so one bad notification does not
    // have to undo the work it reports.
    let transaction = client.transaction().await.unwrap();
    let unknown = notify(
        &transaction,
        &NotificationInput::new(owner, "fleet_exploded", "Title", "Message"),
    )
    .await;
    assert!(matches!(unknown, Err(NotifyError::UnknownType(name)) if name == "fleet_exploded"));
    let nobody = notify(&transaction, &fleet_returned(i32::MAX)).await;
    assert!(matches!(nobody, Err(NotifyError::UnknownUser(i32::MAX))));
    let empty = notify(
        &transaction,
        &NotificationInput::new(owner, "fleet_returned", " ", "Message"),
    )
    .await;
    assert!(matches!(empty, Err(NotifyError::Invalid(_))));
    let priority = notify(
        &transaction,
        &NotificationInput {
            priority: Some(6),
            ..fleet_returned(owner)
        },
    )
    .await;
    assert!(matches!(priority, Err(NotifyError::Invalid(_))));
    notify(&transaction, &fleet_returned(owner)).await.unwrap();
    transaction.commit().await.unwrap();
    assert_eq!(database.notification_unread_count(owner).await.unwrap(), 1);
}

#[tokio::test]
async fn presets_inherit_live_scoped_defaults_and_preserve_unrelated_channels() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let owner = player(&database, "Owner").await;
    let other = player(&database, "Other").await;
    let client = db.client().await;
    client
        .execute(
            "UPDATE config_parameters SET current_value = 'quiet'
         WHERE parameter_key = 'notifications.default_preset'",
            &[],
        )
        .await
        .unwrap();
    let rows = database.list_notification_preferences(owner).await.unwrap();
    assert!(rows.iter().all(|r| r.inherited
        && r.default_preset == "quiet"
        && r.in_app == r.mandatory
        && !r.sound));
    assert_eq!(
        database
            .create_notification(&fleet_returned(owner))
            .await
            .unwrap(),
        NotifyOutcome::Suppressed
    );
    let saved = database
        .update_notification_preference(
            owner,
            "fleet_returned",
            NotificationPreferenceChange {
                browser: Some(true),
                email: Some(true),
                sms: Some(true),
                min_priority: Some(3),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(saved.inherited && !saved.in_app && !saved.sound);
    client.execute(
        "UPDATE universes SET game_settings = jsonb_build_object('notifications.default_preset', 'balanced')
         WHERE id = (SELECT universe_id FROM users WHERE id = $1)", &[&owner]
    ).await.unwrap();
    assert!(matches!(
        database
            .create_notification(&fleet_returned(other))
            .await
            .unwrap(),
        NotifyOutcome::Stored(_)
    ));
    for preset in [
        "everything",
        "quiet",
        "standard",
        "essentials",
        "balanced",
        "default",
    ] {
        database
            .apply_notification_preset(owner, preset)
            .await
            .unwrap();
        let rows = database.list_notification_preferences(owner).await.unwrap();
        assert!(!rows.is_empty());
        for r in rows {
            assert_eq!(r.inherited, preset == "default");
            assert_eq!(r.default_preset, "balanced");
            let urgent = matches!(r.type_name.as_str(), "under_attack" | "order_failed");
            let essential = urgent
                || r.mandatory
                || r.category == "system"
                || matches!(
                    r.type_name.as_str(),
                    "combat_report" | "joint_attack_invitation" | "private_message"
                );
            assert_eq!(
                r.in_app,
                match preset {
                    "quiet" => r.mandatory,
                    "essentials" => essential,
                    _ => true,
                }
            );
            assert_eq!(
                r.sound,
                preset == "everything" || (matches!(preset, "balanced" | "default") && urgent)
            );
            if r.type_name == "fleet_returned" {
                assert!(r.email && r.sms && r.browser && r.min_priority == 3);
            }
        }
    }
    for (channel, value) in [
        ("inApp", false),
        ("sound", true),
        ("email", true),
        ("browser", false),
        ("sms", false),
    ] {
        database
            .set_notification_channel(owner, channel, value)
            .await
            .unwrap();
    }
    for row in database.list_notification_preferences(owner).await.unwrap() {
        assert_eq!(row.in_app, row.mandatory);
        assert!(row.sound && row.email && !row.browser && !row.sms);
    }
    let selected = database.list_notification_preferences(owner).await.unwrap()[0]
        .type_name
        .clone();
    database
        .set_notification_channel_for(owner, "email", false, Some(std::slice::from_ref(&selected)))
        .await
        .unwrap();
    for row in database.list_notification_preferences(owner).await.unwrap() {
        assert_eq!(row.email, row.type_name != selected);
        assert!(row.sound);
    }
    assert!(database
        .set_notification_channel(owner, "other", true)
        .await
        .is_err());
    database
        .apply_notification_preset(owner, "default")
        .await
        .unwrap();
    assert!(database
        .apply_notification_preset(owner, "invalid")
        .await
        .is_err());
    let saved = database
        .update_notification_preference(owner, "under_attack", in_app(false))
        .await
        .unwrap();
    assert!(!saved.inherited && !saved.in_app && saved.sound);
    client
        .execute(
            "UPDATE universes SET game_settings = game_settings - 'notifications.default_preset'",
            &[],
        )
        .await
        .unwrap();
    assert!(database
        .list_notification_preferences(owner)
        .await
        .unwrap()
        .iter()
        .all(|r| !r.sound && r.in_app == r.mandatory));
}

#[tokio::test]
async fn preferences_decide_what_is_stored() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let owner = player(&database, "Owner").await;
    let other = player(&database, "Other").await;

    let defaults = database.list_notification_preferences(owner).await.unwrap();
    assert!(defaults.iter().all(|row| row.in_app));
    assert!(defaults
        .iter()
        .all(|row| !row.sound && !row.browser && !row.email && !row.sms));

    database
        .update_notification_preference(owner, "fleet_returned", in_app(false))
        .await
        .unwrap();
    assert_eq!(
        database
            .create_notification(&fleet_returned(owner))
            .await
            .unwrap(),
        NotifyOutcome::Suppressed
    );
    assert!(matches!(
        database
            .create_notification(&fleet_returned(other))
            .await
            .unwrap(),
        NotifyOutcome::Stored(_)
    ));
    // Other types of the same category are separate.
    let arrived = NotificationInput::new(owner, "fleet_arrived", "Arrived", "Fleet arrived.");
    assert!(matches!(
        database.create_notification(&arrived).await.unwrap(),
        NotifyOutcome::Stored(_)
    ));

    // A change of one channel keeps the others.
    let changed = database
        .update_notification_preference(
            owner,
            "fleet_returned",
            NotificationPreferenceChange {
                sound: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(changed.sound && !changed.in_app && !changed.browser);

    let threshold = NotificationPreferenceChange {
        min_priority: Some(4),
        ..in_app(true)
    };
    database
        .update_notification_preference(owner, "fleet_returned", threshold)
        .await
        .unwrap();
    for (priority, stored) in [(3, false), (4, true)] {
        let outcome = database
            .create_notification(&NotificationInput {
                priority: Some(priority),
                ..fleet_returned(owner)
            })
            .await
            .unwrap();
        assert_eq!(matches!(outcome, NotifyOutcome::Stored(_)), stored);
    }

    assert_eq!(
        database
            .update_notification_preference(owner, "fleet_exploded", in_app(false))
            .await,
        Err(NotificationPreferenceError::UnknownType)
    );
}

#[tokio::test]
async fn security_notices_cannot_be_switched_off() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let owner = player(&database, "Owner").await;
    for type_name in ["security_notice", "privacy_notice"] {
        assert_eq!(
            database
                .update_notification_preference(owner, type_name, in_app(false))
                .await,
            Err(NotificationPreferenceError::Mandatory)
        );
        // Not even by a row written some other way, a threshold, or an
        // administrator who disables the type.
        db.client()
            .await
            .execute(
                "INSERT INTO notification_preferences
                    (user_id, notification_type_id, enabled, min_priority)
                 SELECT $1, id, FALSE, 5 FROM notification_types WHERE type_name = $2",
                &[&owner, &type_name],
            )
            .await
            .unwrap();
        db.client()
            .await
            .execute(
                "UPDATE notification_types SET is_active = FALSE WHERE type_name = $1",
                &[&type_name],
            )
            .await
            .unwrap();
        let outcome = database
            .create_notification(&NotificationInput {
                priority: Some(1),
                ..NotificationInput::new(owner, type_name, "Notice", "Something changed.")
            })
            .await
            .unwrap();
        assert!(matches!(outcome, NotifyOutcome::Stored(_)));
    }
}

#[tokio::test]
async fn cleanup_removes_only_old_archived_and_expired_rows_in_batches() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let owner = player(&database, "Owner").await;
    for _ in 0..8 {
        database
            .create_notification(&fleet_returned(owner))
            .await
            .unwrap();
    }
    let client = db.client().await;
    client
        .batch_execute(
            "WITH numbered AS (SELECT id, row_number() OVER (ORDER BY id) AS n FROM notifications)
             UPDATE notifications SET
                is_archived = n <= 5,
                archived_at = CASE WHEN n <= 4 THEN now() - INTERVAL '31 days'
                                   WHEN n = 5 THEN now() - INTERVAL '29 days' END,
                expires_at = CASE WHEN n = 6 THEN now() - INTERVAL '1 minute'
                                  WHEN n = 7 THEN now() + INTERVAL '1 day' END
             FROM numbered WHERE numbered.id = notifications.id",
        )
        .await
        .unwrap();

    for expected in [3, 1, 0] {
        assert_eq!(
            database
                .cleanup_archived_notifications_older_than_days(30, 3)
                .await
                .unwrap(),
            expected
        );
    }
    assert_eq!(database.cleanup_expired_notifications(10).await.unwrap(), 1);
    assert_eq!(database.cleanup_expired_notifications(10).await.unwrap(), 0);
    let left: i64 = client
        .query_one("SELECT COUNT(*) FROM notifications", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(left, 3);
}

#[tokio::test]
async fn an_unreachable_database_is_an_error_and_not_an_empty_list() {
    let database = Database::from_database_url("postgres://nobody:none@127.0.0.1:1/none").unwrap();
    assert!(database.list_notifications(1, false, 10).await.is_err());
    assert!(database.notification_unread_count(1).await.is_err());
    assert!(database.cleanup_expired_notifications(10).await.is_err());
    assert!(matches!(
        database.create_notification(&fleet_returned(1)).await,
        Err(NotificationCreateError::Unavailable(_))
    ));
}

/// What binaries before migration 108 did to a migrated database.
#[tokio::test]
async fn migration_108_keeps_preferences_and_matches_a_fresh_schema() {
    let old = TestDatabase::create_empty().await;
    old.migrate_through(102).await;
    let client = old.client().await;
    client
        .batch_execute(
            "CREATE INDEX idx_notifications_user_created
                ON notifications (user_id, created_at DESC);
             INSERT INTO users (username, email, password_hash)
             VALUES ('Old', 'old@example.com', 'x');
             INSERT INTO notification_preferences (user_id, notification_type_id, enabled)
             SELECT users.id, types.id, FALSE FROM users, notification_types AS types
             WHERE types.type_name = 'fleet_returned';",
        )
        .await
        .unwrap();
    old.migrate().await;
    let owner: i32 = client
        .query_one("SELECT id FROM users WHERE username = 'Old'", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(
        old.database()
            .create_notification(&fleet_returned(owner))
            .await
            .unwrap(),
        NotifyOutcome::Suppressed
    );

    let fresh = TestDatabase::create().await;
    assert_eq!(shape(&old).await, shape(&fresh).await);
}

async fn shape(db: &TestDatabase) -> Vec<String> {
    db.client()
        .await
        .query(
            "SELECT table_name || '.' || column_name || ' ' || data_type || ' '
                    || is_nullable || ' ' || COALESCE(column_default, '') AS line
             FROM information_schema.columns
             WHERE table_name LIKE 'notification%'
             UNION ALL
             SELECT indexdef FROM pg_indexes WHERE tablename LIKE 'notification%'
             ORDER BY 1",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}

#[tokio::test]
async fn folders_and_literal_search_apply_before_paging_and_stay_owner_scoped() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let owner = player(&database, "FolderOwner").await;
    let other = player(&database, "AnotherPlayer").await;
    let mut ids = Vec::new();
    for (user, title, text) in [
        (owner, "First 100%_Clear", "Fleet arrived"),
        (owner, "Second", "At 100%_CLEAR"),
        (owner, "Third", "At 100xxClear"),
        (other, "Foreign 100%_clear", "Private"),
    ] {
        let NotifyOutcome::Stored(row) = database
            .create_notification(&NotificationInput::new(user, "fleet_returned", title, text))
            .await
            .unwrap()
        else {
            panic!("expected an in-game notification");
        };
        ids.push(row.id);
    }
    let client = db.client().await;
    client
        .batch_execute("UPDATE notifications SET created_at=now()")
        .await
        .unwrap();
    let page = database
        .search_notifications_before(owner, false, 1, None, false, Some(" 100%_cLeAr "))
        .await
        .unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].0.id, ids[1]);
    let cursor = Some((page[0].1, page[0].0.id));
    let next = database
        .search_notifications_before(owner, false, 1, cursor, false, Some("100%_clear"))
        .await
        .unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].0.id, ids[0]);
    assert!(!database.archive_notification(other, ids[1]).await.unwrap());
    assert_eq!(
        database.delete_notification(other, ids[1]).await.unwrap(),
        None
    );
    assert!(database.archive_notification(owner, ids[1]).await.unwrap());
    assert_eq!(database.notification_unread_count(owner).await.unwrap(), 2);
    assert_eq!(
        database
            .list_notifications(owner, false, 10)
            .await
            .unwrap()
            .len(),
        2
    );
    let archived = database
        .search_notifications_before(owner, false, 10, None, true, Some("FLEET_RET"))
        .await
        .unwrap();
    assert_eq!(archived.len(), 1);
    let read = &archived[0].0;
    assert_eq!(read.id, ids[1]);
    assert!(read.is_read && read.read_at_unix.is_some());
    assert!(!database
        .set_notification_archived(other, ids[1], false)
        .await
        .unwrap());
    assert!(database
        .set_notification_archived(owner, ids[1], false)
        .await
        .unwrap());
    assert_eq!(database.notification_unread_count(owner).await.unwrap(), 2);
    assert_eq!(
        database.list_notifications(owner, false, 10).await.unwrap()[1],
        *read
    );
    assert_eq!(
        database.delete_notification(owner, ids[1]).await.unwrap(),
        Some(true)
    );
    assert_eq!(
        database.delete_notification(owner, ids[1]).await.unwrap(),
        None
    );
    assert!(database.archive_notification(owner, ids[0]).await.unwrap());
    assert_eq!(
        database.delete_notification(owner, ids[0]).await.unwrap(),
        Some(true)
    );
    assert_eq!(database.notification_unread_count(other).await.unwrap(), 1);
}

#[tokio::test]
async fn pending_receipt_survives_deletion_and_cleanup_until_delivery_finishes() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let owner = player(&database, "ReceiptOwner").await;
    let other = player(&database, "AnotherBuyer").await;
    let NotifyOutcome::Stored(row) = database
        .create_notification(&NotificationInput::new(
            owner,
            "purchase_receipt",
            "Receipt",
            "Paid",
        ))
        .await
        .unwrap()
    else {
        panic!("receipt must be delivered");
    };
    assert_eq!(
        database.delete_notification(other, row.id).await.unwrap(),
        None
    );
    assert_eq!(
        database.delete_notification(owner, row.id).await.unwrap(),
        Some(false)
    );
    assert!(database.archive_notification(owner, row.id).await.unwrap());
    let client = db.client().await;
    client
        .execute(
            "UPDATE notifications SET archived_at=now()-INTERVAL '31 days' WHERE id=$1",
            &[&row.id],
        )
        .await
        .unwrap();
    assert_eq!(
        database
            .cleanup_archived_notifications_older_than_days(30, 10)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        database.delete_notification(owner, row.id).await.unwrap(),
        Some(false)
    );
    client
        .execute(
            "UPDATE communication_outbox SET state='suppressed', terminal_at=now()
                    WHERE user_id=$1 AND template_key='receipt'",
            &[&owner],
        )
        .await
        .unwrap();
    assert_eq!(
        database.delete_notification(owner, row.id).await.unwrap(),
        Some(true)
    );
}

#[tokio::test]
async fn email_only_notices_are_not_an_inbox_or_archive() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let owner = player(&database, "MailOnly").await;
    let client = db.client().await;
    client
        .execute(
            "INSERT INTO notification_preferences
            (user_id, notification_type_id, enabled, email_enabled)
            SELECT $1,id,FALSE,TRUE FROM notification_types WHERE type_name='fleet_returned'",
            &[&owner],
        )
        .await
        .unwrap();
    assert_eq!(
        database
            .create_notification(&fleet_returned(owner))
            .await
            .unwrap(),
        NotifyOutcome::Suppressed
    );
    let id: i32 = client
        .query_one(
            "SELECT id FROM notifications WHERE user_id=$1 AND delivery_only",
            &[&owner],
        )
        .await
        .unwrap()
        .get(0);
    for archived in [false, true] {
        assert!(database
            .search_notifications_before(owner, false, 10, None, archived, None)
            .await
            .unwrap()
            .is_empty());
        assert!(!database
            .set_notification_archived(owner, id, archived)
            .await
            .unwrap());
    }
    assert_eq!(database.delete_notification(owner, id).await.unwrap(), None);
}
