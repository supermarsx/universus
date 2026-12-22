mod common;

use adapter_provider_payments::fake::FakeAdyen;
use adapter_provider_payments::*;
use common::*;
use serde_json::{json, Value};

const PAYMENT: &str = "PAYMENT0000000001";
const KEY: &str = FakeAdyen::CURRENT_KEY;

async fn shop() -> (FakeAdyen, std::sync::Arc<dyn PaymentGateway>) {
    let fake = FakeAdyen::run().await;
    let gateway = gateway(Provider::Adyen, &fake.settings());
    (fake, gateway)
}

fn authorisation(success: bool) -> Value {
    FakeAdyen::item(
        "AUTHORISATION",
        success,
        PAYMENT,
        "",
        "u1-order",
        (999, "EUR"),
        now(),
    )
}

fn dispute(code: &str) -> Value {
    FakeAdyen::item(
        code,
        true,
        "DISPUTE000000001",
        PAYMENT,
        "u1-order",
        (999, "EUR"),
        now(),
    )
}

async fn paid(gateway: &dyn PaymentGateway) -> PaymentRecord {
    let mut record = open(gateway, "u1-order", money(999, "EUR")).await;
    deliver(
        gateway,
        &mut record,
        &FakeAdyen::webhook(vec![authorisation(true)], KEY),
    )
    .await;
    assert_eq!(record.status(), PaymentStatus::Paid);
    assert_eq!(record.payment_id(), Some(PAYMENT));
    record
}

#[tokio::test]
async fn pay_and_deliver_ten_times() {
    let (_fake, gateway) = shop().await;
    let mut record = paid(&*gateway).await;
    let again = FakeAdyen::webhook(vec![authorisation(true)], KEY);
    for _ in 0..10 {
        assert_eq!(
            deliver(&*gateway, &mut record, &again).await,
            [Outcome::Replayed]
        );
    }
    assert_eq!(record.retained(), money(999, "EUR"));
}

#[tokio::test]
async fn a_failed_attempt_can_be_followed_by_a_good_one() {
    let (_fake, gateway) = shop().await;
    let mut record = open(&*gateway, "u1-order", money(999, "EUR")).await;
    let failed = FakeAdyen::webhook(vec![authorisation(false)], KEY);
    deliver(&*gateway, &mut record, &failed).await;
    assert_eq!(record.status(), PaymentStatus::Failed);
    // The link cannot tell about attempts, so reading it keeps the failure.
    refresh(&*gateway, &mut record).await;
    assert_eq!(record.status(), PaymentStatus::Failed);
    let good = FakeAdyen::webhook(vec![authorisation(true)], KEY);
    deliver(&*gateway, &mut record, &good).await;
    assert_eq!(record.status(), PaymentStatus::Paid);
}

#[tokio::test]
async fn link_states() {
    for (state, expected, flagged) in [
        ("active", PaymentStatus::Pending, false),
        ("paymentPending", PaymentStatus::Pending, false),
        ("expired", PaymentStatus::Expired, false),
        ("completed", PaymentStatus::Paid, false),
        ("paid", PaymentStatus::Paid, false),
        ("brandNew", PaymentStatus::Pending, true),
    ] {
        let (fake, gateway) = shop().await;
        let mut record = open(&*gateway, "u1-order", money(999, "EUR")).await;
        fake.set_link_status(record.checkout_id().unwrap(), state);
        refresh(&*gateway, &mut record).await;
        assert_eq!(record.status(), expected, "{state}");
        assert_eq!(unknown(&record), flagged, "{state}");
        if expected == PaymentStatus::Paid {
            // The link does not name the payment that would be refunded.
            assert_eq!(
                gateway
                    .refund(&record, &refund_of("r1", money(999, "EUR")))
                    .await
                    .unwrap_err(),
                PaymentError::PaymentReferenceUnknown
            );
        }
    }
}

#[tokio::test]
async fn cancel() {
    let (fake, gateway) = shop().await;
    let mut record = open(&*gateway, "u1-order", money(999, "EUR")).await;
    let update = gateway.cancel_checkout(&record).await.unwrap();
    record.apply(&update).unwrap();
    assert_eq!(record.status(), PaymentStatus::Cancelled);

    let record = open(&*gateway, "u1-other", money(999, "EUR")).await;
    fake.set_link_status(record.checkout_id().unwrap(), "completed");
    assert!(matches!(
        gateway.cancel_checkout(&record).await,
        Err(PaymentError::NotAllowedNow(_))
    ));
}

#[tokio::test]
async fn refund_succeeds_then_fails() {
    let (fake, gateway) = shop().await;
    let mut record = paid(&*gateway).await;
    let update = gateway
        .refund(&record, &refund_of("r1", money(400, "EUR")))
        .await
        .unwrap();
    record.apply(&update).unwrap();
    assert_eq!(record.status(), PaymentStatus::Paid);
    assert_eq!(record.refundable().minor(), 599);
    let reference = fake.last_refund_reference();
    assert_eq!(reference, "u1-order.r1");

    let notice = |code: &str| {
        let item = FakeAdyen::item(
            code,
            true,
            "REFUND0000000001",
            PAYMENT,
            &reference,
            (400, "EUR"),
            now(),
        );
        FakeAdyen::webhook(vec![item], KEY)
    };
    deliver(&*gateway, &mut record, &notice("REFUND")).await;
    assert_eq!(record.status(), PaymentStatus::PartlyRefunded);
    assert_eq!(record.refunds().len(), 1);
    deliver(&*gateway, &mut record, &notice("REFUND_FAILED")).await;
    assert_eq!(record.status(), PaymentStatus::Paid);
    assert_eq!(record.retained().minor(), 999);
}

#[tokio::test]
async fn a_failed_capture_takes_the_payment_back() {
    let (_fake, gateway) = shop().await;
    let mut record = paid(&*gateway).await;
    let item = FakeAdyen::item(
        "CAPTURE_FAILED",
        true,
        "CAPTURE000000001",
        PAYMENT,
        "u1-order",
        (999, "EUR"),
        now(),
    );
    deliver(&*gateway, &mut record, &FakeAdyen::webhook(vec![item], KEY)).await;
    assert_eq!(record.status(), PaymentStatus::Failed);
    assert_eq!(record.retained().minor(), 0);
    assert!(record.attention().contains(&Attention::PaymentVoided));
}

#[tokio::test]
async fn disputes_in_any_order() {
    let won = ["CHARGEBACK", "CHARGEBACK_REVERSED"];
    let lost = ["CHARGEBACK", "CHARGEBACK_REVERSED", "SECOND_CHARGEBACK"];
    for (codes, expected, kept) in [
        (&won[..1], PaymentStatus::Disputed, 0),
        (&won[..], PaymentStatus::ChargebackWon, 999),
        (&lost[..], PaymentStatus::ChargebackLost, 0),
    ] {
        for reversed in [false, true] {
            let (_fake, gateway) = shop().await;
            let mut record = paid(&*gateway).await;
            let mut codes = codes.to_vec();
            if reversed {
                codes.reverse();
            }
            for code in codes {
                deliver(
                    &*gateway,
                    &mut record,
                    &FakeAdyen::webhook(vec![dispute(code)], KEY),
                )
                .await;
            }
            assert_eq!(record.status(), expected);
            assert_eq!(record.retained().minor(), kept);
        }
    }
}

#[tokio::test]
async fn bad_webhooks_are_refused() {
    let (_fake, gateway) = shop().await;
    let mut record = open(&*gateway, "u1-order", money(999, "EUR")).await;
    let good = FakeAdyen::webhook(vec![authorisation(true)], KEY);
    let edited = |path: &str, value: Value| {
        let mut webhook = good.clone();
        let mut body: Value = serde_json::from_slice(&webhook.body).unwrap();
        *body.pointer_mut(path).unwrap() = value;
        webhook.body = body.to_string().into_bytes();
        webhook
    };
    let item = "/notificationItems/0/NotificationRequestItem";

    assert_eq!(
        refusal(
            &*gateway,
            &edited(&format!("{item}/amount/value"), json!(1))
        )
        .await,
        WebhookError::NotAuthentic
    );
    let wrong_key = FakeAdyen::webhook(vec![authorisation(true)], &"33".repeat(32));
    assert_eq!(
        refusal(&*gateway, &wrong_key).await,
        WebhookError::NotAuthentic
    );
    let wrong_login = good.clone().with_header("authorization", "Basic eDp5");
    assert_eq!(
        refusal(&*gateway, &wrong_login).await,
        WebhookError::NotAuthentic
    );
    assert_eq!(
        refusal(&*gateway, &edited("/live", json!("true"))).await,
        WebhookError::WrongMode
    );
    let mut other_account = authorisation(true);
    other_account["merchantAccountCode"] = json!("SomebodyElse");
    assert_eq!(
        refusal(&*gateway, &FakeAdyen::webhook(vec![other_account], KEY)).await,
        WebhookError::NotAuthentic
    );
    let mut old = authorisation(true);
    old["eventDate"] = json!("2020-01-01T00:00:00+01:00");
    assert_eq!(
        refusal(&*gateway, &FakeAdyen::webhook(vec![old], KEY)).await,
        WebhookError::OutsideTolerance
    );
    // One bad item spoils the whole webhook.
    let mut body: Value = serde_json::from_slice(&good.body).unwrap();
    let mut second = body["notificationItems"][0].clone();
    second["NotificationRequestItem"]["pspReference"] = json!("FORGED");
    body["notificationItems"]
        .as_array_mut()
        .unwrap()
        .push(second);
    let mut mixed = good.clone();
    mixed.body = body.to_string().into_bytes();
    assert_eq!(refusal(&*gateway, &mixed).await, WebhookError::NotAuthentic);

    let previous = FakeAdyen::webhook(vec![authorisation(true)], FakeAdyen::PREVIOUS_KEY);
    deliver(&*gateway, &mut record, &previous).await;
    assert_eq!(record.status(), PaymentStatus::Paid);
    assert_eq!(
        deliver(&*gateway, &mut record, &good).await,
        [Outcome::Replayed]
    );
}

#[tokio::test]
async fn currencies_with_three_and_no_decimals() {
    let (fake, gateway) = shop().await;
    for (order, amount, sent) in [
        ("u1-dinar", money(2_990, "KWD"), 2990),
        ("u1-yen", money(500, "JPY"), 500),
        // Adyen wants two decimals here, although the króna has none.
        ("u1-krona", money(500, "ISK"), 50_000),
    ] {
        open(&*gateway, order, amount).await;
        let body: Value = serde_json::from_slice(&fake.received().last().unwrap().body).unwrap();
        assert_eq!(body["amount"]["value"], sent);
    }
}

/// Refunds and disputes come only by webhook. The report finds a lost one, and
/// changes nothing where the webhook did arrive.
#[tokio::test]
async fn a_report_finds_lost_notices() {
    let (fake, gateway) = shop().await;
    let mut record = paid(&*gateway).await;
    let mut refund = FakeAdyen::item(
        "REFUND",
        true,
        "REFUND0000000009",
        PAYMENT,
        "u1-order.r1",
        (300, "EUR"),
        now(),
    );
    refund["originalReference"] = PAYMENT.into();
    deliver(
        &*gateway,
        &mut record,
        &FakeAdyen::webhook(vec![refund], KEY),
    )
    .await;
    assert_eq!(record.retained(), money(699, "EUR"));

    let name = "payments_accounting_report_2026_12_21.csv";
    fake.publish_report(
        name,
        &[
            ("Received", PAYMENT, "", "u1-order", "", "9.99 EUR"),
            ("Authorised", PAYMENT, "", "u1-order", "", "9.99 EUR"),
            (
                "Refunded",
                PAYMENT,
                "REFUND0000000009",
                "u1-order",
                "u1-order.r1",
                "-3.00 EUR",
            ),
            (
                "Refunded",
                PAYMENT,
                "REFUND0000000010",
                "u1-order",
                "u1-order.r2",
                "2.00 EUR",
            ),
            (
                "Chargeback",
                PAYMENT,
                "DISPUTE000000001",
                "u1-order",
                "",
                "1.00 EUR",
            ),
        ],
    );
    let ready = FakeAdyen::item("REPORT_AVAILABLE", true, name, "", "", (0, "EUR"), now());
    let notices = gateway
        .verify_webhook(
            FakeAdyen::webhook(vec![ready], KEY).request(),
            std::time::SystemTime::now(),
        )
        .await
        .unwrap();
    assert_eq!(notices[0].report(), Some(name));
    let updates = gateway.report(name).await.unwrap();
    assert_eq!(updates.len(), 4);
    for _ in 0..2 {
        for update in &updates {
            record.apply(update).unwrap();
        }
    }
    assert_eq!(record.retained(), money(399, "EUR"));
    assert_eq!(record.status(), PaymentStatus::Disputed);

    let missing = gateway.report("payments_accounting_report_x.csv").await;
    assert_eq!(
        missing.unwrap_err(),
        PaymentError::NotFound(Provider::Adyen)
    );
    assert!(gateway.report("../secret").await.is_err());
}
