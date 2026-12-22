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
