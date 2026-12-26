//! After a restore nothing is paid, sent or accepted twice, and nobody who was
//! erased is back (BKP-005, BKP-006, PRV-011).

mod payment_support;

use std::time::{Duration, SystemTime};

use adapter_provider_payments::Provider;
use payment_support::{balance, sign_up, Bank, Shop};
use platform_db::PaymentDelivery;
use platform_db::{CommunicationEvidenceKey, Database, ErasedAccount, RepeatedErasure, Restore};
use platform_testkit::TestDatabase;
use serde_json::Value;
use tokio_postgres::Client;

const START: i64 = 1_500;
const NEW_PASSWORD: &str = "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$bmV3";

fn key() -> CommunicationEvidenceKey {
    CommunicationEvidenceKey::new(vec![7; 32]).unwrap()
}

/// The database as a restore to this moment gives it back.
async fn copy_of(source: &Client) -> TestDatabase {
    let copy = TestDatabase::create().await;
    let target = copy.client().await;
    target
        .batch_execute("SET session_replication_role = replica")
        .await
        .unwrap();
    let tables = source
        .query(
            "SELECT format('%I', class.relname),
                    (SELECT string_agg(format('%I', attname), ', ' ORDER BY attnum)
                     FROM pg_attribute WHERE attrelid = class.oid AND attnum > 0
                       AND NOT attisdropped AND attgenerated = '')
             FROM pg_class AS class
             WHERE class.relkind = 'r' AND class.relnamespace = 'public'::REGNAMESPACE",
            &[],
        )
        .await
        .unwrap();
    for table in &tables {
        let (name, columns): (String, String) = (table.get(0), table.get(1));
        let rows: Vec<String> = source
            .query(&format!("SELECT to_jsonb(t)::TEXT FROM {name} AS t"), &[])
            .await
            .unwrap()
            .iter()
            .map(|row| row.get(0))
            .collect();
        target
            .batch_execute(&format!("DELETE FROM {name}"))
            .await
            .unwrap();
        target
            .execute(
                &format!(
                    "INSERT INTO {name} ({columns}) OVERRIDING SYSTEM VALUE
                     SELECT {columns} FROM unnest($1::TEXT[]) AS line,
                            jsonb_populate_record(NULL::{name}, line::JSONB)"
                ),
                &[&rows],
            )
            .await
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
    for counter in source
        .query(
            "SELECT sequencename::TEXT, last_value FROM pg_sequences
             WHERE schemaname = 'public' AND last_value IS NOT NULL",
            &[],
        )
        .await
        .unwrap()
    {
        let (name, last): (String, i64) = (counter.get(0), counter.get(1));
        target
            .execute(
                "SELECT setval(format('public.%I', $1::TEXT)::REGCLASS, $2)",
                &[&name, &last],
            )
            .await
            .unwrap();
    }
    copy
}

async fn mail(client: &Client, user_id: i32, name: &str, due: &str) {
    client
        .execute(
            &format!(
                "INSERT INTO communication_outbox (universe_id, user_id, channel, category,
                        template_key, payload_identity, idempotency_key, available_at)
                 SELECT universe_id, id, 'email', template.category, template.template_key,
                        'account_event:12', $2, now() + INTERVAL '{due}'
                 FROM users, (SELECT * FROM communication_templates WHERE channel = 'email'
                              ORDER BY template_key LIMIT 1) AS template
                 WHERE users.id = $1"
            ),
            &[&user_id, &format!("test-mail-{name}")],
        )
        .await
        .unwrap();
}

async fn mail_states(client: &Client) -> Vec<(String, String)> {
    client
        .query(
            "SELECT idempotency_key, state FROM communication_outbox
             WHERE idempotency_key LIKE 'test-mail-%' ORDER BY idempotency_key",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| {
            (
                row.get::<_, String>(0).replace("test-mail-", ""),
                row.get(1),
            )
        })
        .collect()
}

async fn number(client: &Client, sql: &str) -> i64 {
    client.query_one(sql, &[]).await.unwrap().get(0)
}

async fn open_session(client: &Client, user_id: i32) {
    client
        .execute(
            "INSERT INTO auth_sessions (session_id, family_id, user_id, universe_id,
                    auth_epoch_at_issue, expires_at)
             SELECT 'session-0123456789-0123456789-01-' || id, 'family-0123456789-0123456789-012-' || id,
                    id, universe_id, auth_epoch, now() + INTERVAL '1 day' FROM users WHERE id = $1",
            &[&user_id],
        )
        .await
        .unwrap();
}

/// The recovery runs as the owner of the tables, not as the services do.
fn owner_of(db: &TestDatabase) -> Database {
    Database::from_database_url(&db.owner_url()).unwrap()
}

/// A dump of a database with such rows cannot be restored.
async fn assert_references_hold(client: &Client) {
    let checks = client
        .query(
            "SELECT format('SELECT COUNT(*) FROM %s AS a WHERE %s AND NOT EXISTS (SELECT 1 FROM %s AS b WHERE %s)',
                    conrelid::REGCLASS, string_agg(format('a.%I IS NOT NULL', here.attname), ' AND '),
                    confrelid::REGCLASS,
                    string_agg(format('a.%I = b.%I', here.attname, there.attname), ' AND ')),
                    conname::TEXT
             FROM pg_constraint
             CROSS JOIN LATERAL unnest(conkey, confkey) AS pair (a, b)
             JOIN pg_attribute AS here ON here.attrelid = conrelid AND here.attnum = pair.a
             JOIN pg_attribute AS there ON there.attrelid = confrelid AND there.attnum = pair.b
             WHERE contype = 'f' GROUP BY pg_constraint.oid, conrelid, confrelid, conname",
            &[],
        )
        .await
        .unwrap();
    assert!(checks.len() > 200, "only {} references", checks.len());
    for check in checks {
        let (query, name): (String, String) = (check.get(0), check.get(1));
        assert_eq!(number(client, &query).await, 0, "{name}");
    }
}

fn todo<'a>(report: &'a Value, what: &str) -> Option<&'a Value> {
    report["todo"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["what"] == what)
}

fn refunds_asked(bank: &Bank) -> usize {
    let Bank::Stripe(fake) = bank else {
        unreachable!()
    };
    fake.received()
        .iter()
        .filter(|request| request.method == "POST" && request.path.contains("refunds"))
        .count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn gift_recovery_preserves_delivery_once_and_invalidates_old_codes() {
    let shop = Shop::open(Provider::Stripe).await;
    let db = &shop.database;
    let buyer = shop.user_id;
    let (receiver, _) = sign_up(db, &shop.client, "Receiver").await;
    let buy = |command: &'static str, delivery: PaymentDelivery| {
        let shop = &shop;
        async move {
            let id = db
                .create_payment_order_for(
                    &shop.gateways,
                    payment_support::SITE,
                    "primary",
                    buyer,
                    &payment_support::order_input(Provider::Stripe, command, "dm-500"),
                    &Default::default(),
                    &delivery,
                )
                .await
                .unwrap()
                .order
                .id;
            let order = shop.stored(id).await;
            shop.deliver(&shop.bank.pay(&order, order.amount))
                .await
                .unwrap();
            id
        }
    };
    let claimed = buy("gift-claimed", PaymentDelivery::Code).await;
    let code = db.issue_payment_gift_code(buyer, claimed).await.unwrap();
    let open = buy("gift-open", PaymentDelivery::Code).await;
    let old = db.issue_payment_gift_code(buyer, open).await.unwrap();
    let restored_to = shop
        .client
        .query_one("SELECT now()", &[])
        .await
        .unwrap()
        .get(0);
    let copy = copy_of(&shop.client).await;
    let restored = copy.client().await;
    db.redeem_payment_gift(receiver, &code).await.unwrap();
    let rotated = db.issue_payment_gift_code(buyer, open).await.unwrap();
    buy("gift-direct", PaymentDelivery::Player("Receiver".into())).await;
    let (later, _) = sign_up(db, &shop.client, "Later").await;
    buy("gift-too-late", PaymentDelivery::Player("Later".into())).await;
    let (database, lost) = (owner_of(&copy), owner_of(&shop.db));
    let key = key();
    let restore = Restore {
        restored_to,
        lost_until: SystemTime::now(),
        lost: Some(&lost),
        erased: &[],
        evidence_key: &key,
        gateways: None,
    };
    database
        .skip_numbers_after_restore(Some(&lost), None)
        .await
        .unwrap();
    for _ in 0..2 {
        let report = database.settle_after_restore(&restore).await.unwrap();
        assert_eq!(
            todo(&report, "payments_without_account").unwrap()["count"],
            1
        );
        assert_eq!(balance(&restored, buyer).await, START);
        assert_eq!(balance(&restored, receiver).await, START + 1_000);
        assert_eq!(
            number(&restored, "SELECT COUNT(*) FROM payment_gifts").await,
            3
        );
        assert_eq!(
            number(&restored, "SELECT COUNT(code_hash) FROM payment_gifts").await,
            0
        );
        assert!(
            database
                .payment_order(buyer, claimed)
                .await
                .unwrap()
                .gift_redeemed
        );
        assert!(database
            .issue_payment_gift_code(buyer, claimed)
            .await
            .is_err());
    }
    for invalid in [code, old, rotated] {
        assert!(database
            .redeem_payment_gift(receiver, &invalid)
            .await
            .is_err());
    }
    // Without a lost database even a code in the original snapshot is unsafe.
    let unsafe_code = database.issue_payment_gift_code(buyer, open).await.unwrap();
    database
        .settle_after_restore(&Restore {
            lost: None,
            ..restore
        })
        .await
        .unwrap();
    assert!(database
        .redeem_payment_gift(receiver, &unsafe_code)
        .await
        .is_err());
    let fresh = database.issue_payment_gift_code(buyer, open).await.unwrap();
    assert_eq!(
        database
            .redeem_payment_gift(receiver, &fresh)
            .await
            .unwrap(),
        500
    );
    assert_eq!(balance(&restored, receiver).await, START + 1_500);
    assert_eq!(balance(&restored, buyer).await, START);
    database.settle_after_restore(&restore).await.unwrap();
    assert!(database.issue_payment_gift_code(buyer, open).await.is_err());

    // A conflicting claim in another timeline must never move delivery to a
    // different player or reopen the code. This account was never restored.
    let conflict = db.issue_payment_gift_code(buyer, open).await.unwrap();
    db.redeem_payment_gift(later, &conflict).await.unwrap();
    let error = database.settle_after_restore(&restore).await.unwrap_err();
    assert!(error.contains("cannot verify gift delivery"), "{error}");
    assert_eq!(balance(&restored, receiver).await, START + 1_500);
    assert!(database.issue_payment_gift_code(buyer, open).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_happened_since_is_neither_repeated_nor_forgotten() {
    let shop = Shop::open(Provider::Stripe).await;
    let lost = &shop.client;
    let (bob, _) = sign_up(&shop.database, lost, "Bob").await;
    let (carol, universe) = sign_up(&shop.database, lost, "Carol").await;
    let (waiting, paid) = shop.buy("command-0").await;
    let open = shop.order("command-1").await;
    for (name, due) in [
        ("a-sent", "-1 minute"),
        ("b-due", "-1 minute"),
        ("c-later", "3 days"),
    ] {
        mail(lost, bob, name, due).await;
    }
    open_session(lost, bob).await;
    lost.batch_execute(&format!(
        "INSERT INTO auth_second_factors(user_id, secret_key_id, secret_nonce, secret_ciphertext, confirmed_at)
         VALUES ({bob}, 'test', decode(repeat('00', 12), 'hex'), decode(repeat('00', 36), 'hex'), now());
         INSERT INTO auth_passkeys (user_id, credential_id, name, credential) VALUES ({bob}, 'test', 'Phone', '{{}}');
         INSERT INTO auth_passkey_challenges (user_id, challenge_id, kind, state, auth_epoch)
         VALUES ({bob}, 'pending', 'login', '{{}}', 0)"
    )).await.unwrap();

    // The chosen moment.
    let restored_to: SystemTime = lost.query_one("SELECT now()", &[]).await.unwrap().get(0);
    let copy = copy_of(lost).await;
    let restored = copy.client().await;

    // What happens afterwards, and is lost.
    // Carol orders something before she is erased.
    let hers = shop.order("command-hers").await.id;
    lost.batch_execute(&format!(
        "UPDATE payment_orders SET user_id = {carol} WHERE id = {hers}"
    ))
    .await
    .unwrap();
    shop.deliver(&shop.bank.pay(&open, open.amount))
        .await
        .unwrap();
    let (second, _) = shop.buy("command-2").await;
    // Paid, but the notice of the gateway had not arrived when all was lost.
    let unheard = shop.order("command-unheard").await;
    shop.bank.pay(&unheard, unheard.amount);
    shop.refund(&waiting, waiting.amount).await;
    shop.deliver(&shop.bank.refunded(&waiting, &paid, 1, waiting.amount))
        .await
        .unwrap();
    let asked = refunds_asked(&shop.bank);
    assert_eq!(asked, 1);
    lost.batch_execute(&format!(
        "UPDATE communication_outbox SET state = 'sent', sent_at = now(), terminal_at = now(),
                updated_at = now() WHERE idempotency_key = 'test-mail-a-sent';
         UPDATE users SET password_hash = '{NEW_PASSWORD}' WHERE id = {bob};
         INSERT INTO privacy_legal_holds (universe_id, user_id, reason, review_on)
         SELECT universe_id, id, 'A court asked for it', CURRENT_DATE + 9 FROM users WHERE id = {bob};
         INSERT INTO communication_blocks (channel, address_hmac, reason)
         VALUES ('email', decode(repeat('ab', 32), 'hex'), 'complaint');"
    ))
    .await
    .unwrap();
    let erased = ErasedAccount {
        universe_id: universe,
        user_id: carol,
        request_id: 4711,
        erased_at: SystemTime::now(),
    };
    assert_eq!(
        owner_of(&shop.db)
            .repeat_erasure(&erased, &key())
            .await
            .unwrap(),
        RepeatedErasure::Erased
    );
    let (dave, _) = sign_up(&shop.database, lost, "Dave").await;
    // Frank's universe came from another shard, where he still is.
    let (frank, _) = sign_up(&shop.database, lost, "Frank").await;
    lost.batch_execute(&format!(
        "WITH moved AS (INSERT INTO universes (name, speed) VALUES ('Moved', 1) RETURNING id)
         UPDATE users SET universe_id = (SELECT id FROM moved) WHERE id = {frank}"
    ))
    .await
    .unwrap();

    let (database, lost_database) = (owner_of(&copy), owner_of(&shop.db));
    let key = key();
    let restore = Restore {
        restored_to,
        lost_until: SystemTime::now(),
        lost: Some(&lost_database),
        erased: &[],
        evidence_key: &key,
        gateways: Some(&shop.gateways),
    };
    database
        .skip_numbers_after_restore(Some(&lost_database), None)
        .await
        .unwrap();
    let mut reports = Vec::new();
    // The second time an operator repeats the command.
    for round in 0..2 {
        let report = database.settle_after_restore(&restore).await.unwrap();
        assert_eq!(
            balance(&restored, shop.user_id).await,
            START + 1_500,
            "round {round}: three payments kept, one refunded: {report:#}"
        );
        assert_eq!(refunds_asked(&shop.bank), asked, "no second refund");
        assert_eq!(
            mail_states(&restored).await,
            [
                ("a-sent", "sent"),
                ("b-due", "dead"),
                ("c-later", "pending")
            ]
            .map(|(name, state)| (name.to_string(), state.to_string()))
        );
        reports.push(report);
    }
    let report = &reports[0];
    assert_eq!(report["accessClosed"]["passkeys"], 1);
    assert_eq!(report["accessClosed"]["passkeyChallenges"], 1);
    assert_eq!(
        number(&restored, "SELECT COUNT(*) FROM auth_passkeys").await,
        0
    );
    assert_eq!(
        number(&restored, "SELECT COUNT(*) FROM auth_passkey_challenges").await,
        0
    );
    assert_eq!(report["payments"]["credited"]["orders"], 3, "{report:#}");
    assert_eq!(
        number(
            &restored,
            "SELECT COUNT(*) FROM communication_outbox
                WHERE category = 'transactional' AND state IN ('pending', 'retry', 'leased')
                  AND idempotency_key NOT LIKE 'test-mail-%'"
        )
        .await,
        1,
        "only the payment nobody had heard of needs a receipt, and only one"
    );
    assert_eq!(
        number(
            &restored,
            &format!(
                "SELECT id FROM payment_orders WHERE reference = '{}'",
                second.reference
            )
        )
        .await,
        second.id
    );
    assert_eq!(
        number(
            &restored,
            "SELECT COUNT(*) FROM auth_sessions WHERE revoked_at IS NULL"
        )
        .await,
        0
    );
    assert_eq!(
        number(&restored, "SELECT COUNT(*) FROM communication_blocks").await,
        1
    );
    let password: String = restored
        .query_one("SELECT password_hash FROM users WHERE id = $1", &[&bob])
        .await
        .unwrap()
        .get(0);
    assert_eq!(password, NEW_PASSWORD);
    assert_eq!(report["erasures"]["repeated"], 1);
    assert_eq!(reports[1]["erasures"]["alreadyErased"], 1);
    assert_eq!(
        number(
            &restored,
            "SELECT COUNT(*) FROM users WHERE username ILIKE '%carol%' OR email ILIKE '%carol%'"
        )
        .await,
        0
    );
    assert_eq!(
        number(
            &restored,
            &format!(
                "SELECT COUNT(*) FROM privacy_legal_holds WHERE user_id = {bob}
                 AND released_at IS NULL AND reason = 'A court asked for it'"
            )
        )
        .await,
        1
    );
    assert!(todo(report, "payments_without_account").is_none());
    assert_eq!(
        number(
            &restored,
            &format!("SELECT COUNT(*) FROM payment_orders WHERE id = {hers} AND user_id = {carol}")
        )
        .await,
        1
    );
    let gone = todo(report, "accounts_lost").expect("Dave has to be told");
    assert_eq!(gone["accounts"][0]["userId"], dave);
    assert_eq!(gone["count"], 1);
    let moved = todo(report, "universe_not_here_yet").expect("Frank is on another shard");
    assert_eq!(moved["accounts"][0]["userId"], frank);
    let (next, _) = sign_up(&copy.database(), &restored, "Erin").await;
    assert!(next > dave, "no number is given out twice");
    assert_references_hold(&restored).await;
}

/// Without the lost database: an account from the list of the backups, and the
/// careful side for everything else.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_the_lost_database_nothing_unclear_goes_out() {
    let shop = Shop::open(Provider::Stripe).await;
    let (bob, universe) = sign_up(&shop.database, &shop.client, "Bob").await;
    let (order, _) = shop.buy("command-0").await;
    // Requested before the chosen moment and carried out after it.
    shop.refund(&order, order.amount).await;
    shop.client
        .batch_execute(
            "UPDATE payment_refunds SET state = 'requested', attempts = 0,
                    created_at = now() - INTERVAL '2 days'",
        )
        .await
        .unwrap();
    mail(&shop.client, bob, "due", "-1 minute").await;
    let asked = refunds_asked(&shop.bank);
    let (newcomer, _) = sign_up(&shop.database, &shop.client, "Newcomer").await;
    // By the clock of the database, as in the list.
    let times = shop
        .client
        .query_one(
            "SELECT now(), created_at - INTERVAL '1 second' FROM users WHERE id = $1",
            &[&newcomer],
        )
        .await
        .unwrap();
    let entry = |user_id, erased_at| ErasedAccount {
        universe_id: universe,
        user_id,
        request_id: 99 + user_id,
        erased_at,
    };
    let erased = [entry(bob, times.get(0)), entry(newcomer, times.get(1))];
    let key = key();
    let restored = owner_of(&shop.db);
    restored
        .skip_numbers_after_restore(None, Some(Duration::ZERO))
        .await
        .unwrap();
    let report = restored
        .settle_after_restore(&Restore {
            restored_to: SystemTime::now(),
            lost_until: SystemTime::now(),
            lost: None,
            erased: &erased,
            evidence_key: &key,
            gateways: Some(&shop.gateways),
        })
        .await
        .unwrap();
    assert_eq!(
        refunds_asked(&shop.bank),
        asked,
        "the gateway was asked, not paid again"
    );
    assert_eq!(
        number(
            &shop.client,
            "SELECT COUNT(*) FROM payment_refunds WHERE state = 'sent'"
        )
        .await,
        1
    );
    assert_eq!(mail_states(&shop.client).await[0].1, "dead");
    assert_eq!(report["erasures"]["repeated"], 1, "{report:#}");
    // Somebody else may have got the number, so this is left to a person.
    let unclear = todo(&report, "erasure_unclear").expect("a hint");
    assert_eq!(unclear["userId"], newcomer);
    assert_eq!(
        number(
            &shop.client,
            "SELECT COUNT(*) FROM users WHERE username = 'Newcomer' AND privacy_erased_at IS NULL"
        )
        .await,
        1
    );
    assert!(todo(&report, "no_lost_database").is_some());
}

/// The directory and a second shard were restored a moment apart.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_directory_and_the_shards_are_brought_together() {
    let (first, second) = (TestDatabase::create().await, TestDatabase::create().await);
    let (one, two) = (first.client().await, second.client().await);
    two.batch_execute(
        "SET session_replication_role = replica; UPDATE universes SET id = id + 5000 WHERE id > 0;
                       SELECT setval('users_id_seq', 1000000);",
    )
    .await
    .unwrap();
    let (known, universe) = sign_up(&first.database(), &one, "Known").await;
    let (forgotten, elsewhere) = sign_up(&second.database(), &two, "Forgotten").await;
    one.batch_execute(&format!(
        "INSERT INTO directory_shards (shard_id, ordinal) VALUES ('shard-1', 0), ('shard-2', 1)
         ON CONFLICT DO NOTHING;
         INSERT INTO directory_universes (universe_id, shard_id) VALUES ({universe}, 'shard-1'),
                ({elsewhere}, 'shard-2') ON CONFLICT DO NOTHING;
         INSERT INTO directory_accounts (username_normalized, email_hmac, universe_id, user_id) VALUES
                ('known', decode(repeat('01', 32), 'hex'), {universe}, {known}),
                ('gone', decode(repeat('02', 32), 'hex'), {elsewhere}, 77);
         INSERT INTO directory_email_claims (email_hmac, universe_id, user_id, purpose, expires_at)
         VALUES (decode(repeat('03', 32), 'hex'), {elsewhere}, 77, 'undo', now() + INTERVAL '1 day');"
    ))
    .await
    .unwrap();
    two.batch_execute("DELETE FROM directory_sync_queue")
        .await
        .unwrap();
    let shards = [
        ("shard-1".to_string(), owner_of(&first)),
        ("shard-2".to_string(), owner_of(&second)),
    ];
    let directory = owner_of(&first);
    let found = directory.check_directory(&shards, false).await.unwrap();
    assert_eq!(found["problems"].as_array().unwrap().len(), 1, "{found:#}");
    assert_eq!(
        number(&one, "SELECT COUNT(*) FROM directory_accounts").await,
        2
    );

    let report = directory.check_directory(&shards, true).await.unwrap();
    assert_eq!(
        report["problems"].as_array().unwrap().len(),
        0,
        "{report:#}"
    );
    assert_eq!(report["repaired"]["entriesRemoved"], 1);
    assert_eq!(
        number(&one, "SELECT COUNT(*) FROM directory_accounts").await,
        1
    );
    assert_eq!(
        number(&one, "SELECT COUNT(*) FROM directory_email_claims").await,
        0
    );
    assert_eq!(
        number(&two, "SELECT user_id::BIGINT FROM directory_sync_queue").await,
        i64::from(forgotten)
    );

    // Given the wrong way round it must not repair, but say so.
    let swapped = [
        ("shard-2".to_string(), owner_of(&first)),
        ("shard-1".to_string(), owner_of(&second)),
    ];
    let report = directory.check_directory(&swapped, false).await.unwrap();
    assert!(
        report["problems"].as_array().unwrap().len() >= 2,
        "{report:#}"
    );
}
