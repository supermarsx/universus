//! The buyer has paid and no notice ever arrives. The real scheduler program
//! asks the (local) gateway and credits the order, once.

use adapter_provider_payments::fake::FakeStripe;
use adapter_provider_payments::{Gateways, Locale, Provider};
use platform_db::{AccountCreateInput, PaymentOrderInput};
use platform_testkit::TestDatabase;

async fn run_scheduler(db: &TestDatabase, settings: &[(String, String)]) {
    // One run in each interval of a second.
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
    let mut program = std::process::Command::new(env!("CARGO_BIN_EXE_app-scheduler-worker"));
    program
        .env("DATABASE_URL", db.connection_url())
        .env("SCHEDULER_RUN_ONCE", "true")
        .env("PAYMENTS_INTERVAL_SECS", "1")
        .env("UNIVERSUS_ENV", "test")
        .env_remove("REALTIME_GATEWAY_URL")
        .envs(settings.iter().cloned());
    let output = tokio::task::spawn_blocking(move || program.output().unwrap())
        .await
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{text}");
    for (name, value) in settings {
        assert!(
            name.ends_with("_URL") || !text.contains(value),
            "{name} is in the log"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_scheduler_finishes_a_purchase_without_a_notice() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let fake = FakeStripe::run().await;
    let settings = fake.settings();
    let gateways = Gateways::from_settings(
        |name| {
            Ok(settings
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone()))
        },
        "test",
    );
    let buyer: i32 = database
        .register_account_with_starting_state(AccountCreateInput {
            username: "Buyer".to_string(),
            email: "buyer@example.test".to_string(),
            password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
        })
        .await
        .unwrap()
        .id
        .parse()
        .unwrap();
    platform_testkit::verify_address(&client, buyer).await;
    database
        .create_payment_order(
            &gateways,
            "http://localhost:8080",
            "s",
            buyer,
            &PaymentOrderInput {
                command_id: "command-1".to_string(),
                pack: "dm-500".to_string(),
                currency: "USD".to_string(),
                provider: Provider::Stripe,
                country: "PT".to_string(),
                accepts_terms: true,
                accepts_immediate_delivery: true,
                is_old_enough: true,
                locale: Locale::PtPt,
            },
        )
        .await
        .unwrap();
    fake.finish("cs_test_1", "paid", "succeeded");
    for _ in 0..2 {
        client
            .batch_execute(
                "UPDATE payment_orders SET next_check_at = now() WHERE next_check_at IS NOT NULL",
            )
            .await
            .unwrap();
        run_scheduler(&db, &settings).await;
        let row = client
            .query_one(
                "SELECT status, credited::BIGINT, (SELECT COUNT(*) FROM dark_matter_ledger
                                                   WHERE kind = 'purchase')
                 FROM payment_orders",
                &[],
            )
            .await
            .unwrap();
        assert_eq!(
            (row.get(0), row.get(1), row.get(2)),
            ("paid", 500_i64, 1_i64)
        );
    }
}

/// Starts the scheduler, and ends the process as soon as the gateway has got a
/// request whose path ends like this. The gateway does the work, and its answer
/// comes too late.
async fn kill_scheduler_at(
    db: &TestDatabase,
    settings: &[(String, String)],
    fake: &FakeStripe,
    end: &str,
) {
    let count = || {
        fake.received()
            .iter()
            .filter(|request| request.method == "POST" && request.path.ends_with(end))
            .count()
    };
    let before = count();
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
    let mut program = std::process::Command::new(env!("CARGO_BIN_EXE_app-scheduler-worker"));
    let mut child = program
        .env("DATABASE_URL", db.connection_url())
        .env("SCHEDULER_RUN_ONCE", "true")
        .env("PAYMENTS_INTERVAL_SECS", "1")
        .env("UNIVERSUS_ENV", "test")
        .env_remove("REALTIME_GATEWAY_URL")
        .envs(settings.iter().cloned())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut is_reached = false;
    for _ in 0..3_000 {
        is_reached = count() > before;
        if is_reached {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(is_reached, "the scheduler never asked for {end}");
}

/// The scheduler is killed after each request to the gateway whose answer
/// matters: the repeated page of a cancelled order, its closing, and a refund.
/// The next one finishes the work, and nothing happens twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_killed_scheduler_leaves_no_page_open_and_no_refund_twice() {
    use adapter_provider_payments::fake::Fault;
    use std::time::Duration;

    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let fake = FakeStripe::run().await;
    let settings = fake.settings();
    let gateways = Gateways::from_settings(
        |name| {
            Ok(settings
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone()))
        },
        "test",
    );
    let buyer: i32 = database
        .register_account_with_starting_state(AccountCreateInput {
            username: "Buyer".to_string(),
            email: "buyer@example.test".to_string(),
            password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
        })
        .await
        .unwrap()
        .id
        .parse()
        .unwrap();
    platform_testkit::verify_address(&client, buyer).await;
    let input = |command: &str| PaymentOrderInput {
        command_id: command.to_string(),
        pack: "dm-500".to_string(),
        currency: "USD".to_string(),
        provider: Provider::Stripe,
        country: "PT".to_string(),
        accepts_terms: true,
        accepts_immediate_delivery: true,
        is_old_enough: true,
        locale: Locale::PtPt,
    };
    let site = "http://localhost:8080";
    let make_due =
        "UPDATE payment_orders SET next_check_at = now() WHERE next_check_at IS NOT NULL;
                    UPDATE payment_refunds SET next_attempt_at = now() WHERE state = 'requested'";

    // The buyer's process ends while the page is made, and the order is given up.
    let first = input("command-1");
    fake.fail_next([Fault::WorkThenHang]);
    let lost = database.create_payment_order(&gateways, site, "s", buyer, &first);
    tokio::time::timeout(Duration::from_secs(2), lost)
        .await
        .expect_err("nobody waits for the answer");
    let order: i64 = client
        .query_one("SELECT id FROM payment_orders", &[])
        .await
        .unwrap()
        .get(0);
    let given_up = database
        .cancel_payment_order(&gateways, buyer, order)
        .await
        .unwrap();
    assert_eq!(given_up.status, "cancelled");
    for end in ["/checkout/sessions", "/expire"] {
        client.batch_execute(make_due).await.unwrap();
        if end == "/expire" {
            // The page is asked for again, then its closing gets no answer.
            fake.fail_next([Fault::WorkThenWait(Duration::ZERO), Fault::WorkThenHang]);
        } else {
            fake.fail_next([Fault::WorkThenHang]);
        }
        kill_scheduler_at(&db, &settings, &fake, end).await;
        let row = client
            .query_one("SELECT status, can_be_paid FROM payment_orders", &[])
            .await
            .unwrap();
        assert_eq!((row.get(0), row.get(1)), ("cancelled", true));
    }
    client.batch_execute(make_due).await.unwrap();
    run_scheduler(&db, &settings).await;
    let row = client
        .query_one(
            "SELECT status, can_be_paid, checkout_id, next_check_at IS NULL FROM payment_orders",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(
        (row.get(0), row.get(1), row.get(2), row.get(3)),
        ("cancelled", false, "cs_test_1", true)
    );

    // A refund whose answer nobody hears.
    database
        .create_payment_order(&gateways, site, "s", buyer, &input("command-2"))
        .await
        .unwrap();
    fake.finish("cs_test_2", "paid", "succeeded");
    client.batch_execute(make_due).await.unwrap();
    run_scheduler(&db, &settings).await;
    client
        .batch_execute(
            "INSERT INTO payment_refunds (order_id, amount_minor, reason)
             SELECT id, 299, 'test' FROM payment_orders WHERE status = 'paid'",
        )
        .await
        .unwrap();
    // Nothing else is due, so the refund is the only request.
    client
        .batch_execute("UPDATE payment_orders SET next_check_at = NULL")
        .await
        .unwrap();
    fake.fail_next([Fault::WorkThenHang]);
    kill_scheduler_at(&db, &settings, &fake, "/refunds").await;
    fake.set_refund_status("re_1", "succeeded");
    for _ in 0..2 {
        client.batch_execute(make_due).await.unwrap();
        run_scheduler(&db, &settings).await;
    }
    let asked = fake
        .received()
        .iter()
        .filter(|request| request.method == "POST" && request.path.ends_with("/refunds"))
        .count();
    assert_eq!(asked, 1, "found again, not made again");
    let row = client
        .query_one(
            "SELECT (SELECT state FROM payment_refunds),
                    (SELECT status FROM payment_orders WHERE id <> $1),
                    dark_matter::BIGINT,
                    (SELECT SUM(amount) FROM dark_matter_ledger WHERE user_id = users.id)::BIGINT,
                    (SELECT SUM(amount) FROM dark_matter_ledger
                     WHERE kind LIKE 'purchase%')::BIGINT
             FROM users WHERE id = $2",
            &[&order, &buyer],
        )
        .await
        .unwrap();
    assert_eq!((row.get(0), row.get(1)), ("sent", "refunded"));
    assert_eq!(row.get::<_, i64>(2), row.get::<_, i64>(3));
    assert_eq!(row.get::<_, i64>(4), 0, "paid and returned");
}
