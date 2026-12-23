mod common;

use adapter_provider_payments::fake::{FakePayPal, Fault};
use adapter_provider_payments::*;
use common::*;
use serde_json::{json, Value};

const HOOK: &str = "WEBHOOKNEW";

async fn shop() -> (FakePayPal, std::sync::Arc<dyn PaymentGateway>) {
    let fake = FakePayPal::run().await;
    let gateway = gateway(Provider::PayPal, &fake.settings());
    (fake, gateway)
}

async fn approved(fake: &FakePayPal, gateway: &dyn PaymentGateway) -> PaymentRecord {
    let mut record = open(gateway, "u1-order", money(999, "USD")).await;
    let order = record.checkout_id().unwrap().to_owned();
    fake.set_order(&order, "/status", json!("APPROVED"));
    let event = fake.event(
        "CHECKOUT.ORDER.APPROVED",
        json!({ "id": order }),
        HOOK,
        now(),
    );
    deliver(gateway, &mut record, &event).await;
    assert!(record.needs_capture());
    assert_eq!(record.status(), PaymentStatus::Pending);
    assert_eq!(record.retained().minor(), 0, "approval is not payment");
    record
}

async fn paid(fake: &FakePayPal, gateway: &dyn PaymentGateway) -> PaymentRecord {
    let mut record = approved(fake, gateway).await;
    let update = gateway.capture(&record).await.unwrap();
    record.apply(&update).unwrap();
    assert!(!record.needs_capture());
    assert_eq!(record.status(), PaymentStatus::Paid);
    record
}

fn captured(fake: &FakePayPal, record: &PaymentRecord) -> Value {
    json!({
        "id": record.payment_id().unwrap(),
        "links": [{
            "rel": "up",
            "href": format!("{}/v2/payments/captures/{}", fake.base_url(), record.payment_id().unwrap()),
        }],
    })
}

#[tokio::test]
async fn approve_capture_and_deliver_ten_times() {
    let (fake, gateway) = shop().await;
    let mut record = paid(&fake, &*gateway).await;
    let event = fake.event(
        "PAYMENT.CAPTURE.COMPLETED",
        captured(&fake, &record),
        HOOK,
        now(),
    );
    for _ in 0..10 {
        for outcome in deliver(&*gateway, &mut record, &event).await {
            assert!(!matches!(outcome, Outcome::Changed { .. }));
        }
    }
    assert_eq!(record.retained(), money(999, "USD"));
    // A second capture changes nothing.
    let update = gateway.capture(&record).await.unwrap();
    assert_eq!(record.apply(&update).unwrap(), Outcome::Unchanged);
}

#[tokio::test]
async fn failed_and_unknown_captures_are_not_paid() {
    for (state, expected, flagged) in [
        ("DECLINED", PaymentStatus::Failed, false),
        ("FAILED", PaymentStatus::Failed, false),
        ("PENDING", PaymentStatus::Pending, false),
        ("BRAND_NEW", PaymentStatus::Pending, true),
    ] {
        let (fake, gateway) = shop().await;
        let mut record = approved(&fake, &*gateway).await;
        fake.set_capture_status(state);
        let update = gateway.capture(&record).await.unwrap();
        record.apply(&update).unwrap();
        assert_eq!(record.status(), expected, "{state}");
        assert_eq!(record.retained().minor(), 0);
        assert_eq!(unknown(&record), flagged, "{state}");
    }
}

#[tokio::test]
async fn a_changed_order_is_never_captured() {
    for (path, value) in [
        ("/purchase_units/0/amount/value", "0.01"),
        ("/purchase_units/0/custom_id", "u1-someone-else"),
    ] {
        let (fake, gateway) = shop().await;
        let record = approved(&fake, &*gateway).await;
        fake.set_order(record.checkout_id().unwrap(), path, json!(value));
        assert!(matches!(
            gateway.capture(&record).await,
            Err(PaymentError::UnexpectedResponse { .. })
        ));
        assert!(!fake
            .received()
            .iter()
            .any(|request| request.path.ends_with("/capture")));
    }
}

#[tokio::test]
async fn cancelled_orders_are_not_captured_even_if_approved_later() {
    let (fake, gateway) = shop().await;
    let mut record = open(&*gateway, "u1-order", money(999, "USD")).await;
    let update = gateway.cancel_checkout(&record).await.unwrap();
    record.apply(&update).unwrap();
    assert_eq!(record.status(), PaymentStatus::Cancelled);

    let order = record.checkout_id().unwrap().to_owned();
    fake.set_order(&order, "/status", json!("APPROVED"));
    let event = fake.event(
        "CHECKOUT.ORDER.APPROVED",
        json!({ "id": order }),
        HOOK,
        now(),
    );
    deliver(&*gateway, &mut record, &event).await;
    assert!(!record.needs_capture());
    assert_eq!(record.status(), PaymentStatus::Cancelled);
    assert!(gateway.capture(&record).await.is_err());

    let record = paid(&fake, &*gateway).await;
    assert!(matches!(
        gateway.cancel_checkout(&record).await,
        Err(PaymentError::NotAllowedNow(_))
    ));
}

#[tokio::test]
async fn forgotten_orders_expire() {
    let (fake, gateway) = shop().await;
    let mut record = open(&*gateway, "u1-order", money(999, "USD")).await;
    fake.forget_order(record.checkout_id().unwrap());
    assert_eq!(
        gateway.refresh(&record).await.unwrap_err(),
        PaymentError::NotFound(Provider::PayPal)
    );
    record.mark_expired();
    assert_eq!(record.status(), PaymentStatus::Expired);
}

#[tokio::test]
async fn refunds() {
    let (fake, gateway) = shop().await;
    let mut record = paid(&fake, &*gateway).await;
    let update = gateway
        .refund(&record, &refund_of("r1", money(400, "USD")))
        .await
        .unwrap();
    record.apply(&update).unwrap();
    assert_eq!(record.status(), PaymentStatus::PartlyRefunded);
    let event = fake.event(
        "PAYMENT.CAPTURE.REFUNDED",
        captured(&fake, &record),
        HOOK,
        now(),
    );
    deliver(&*gateway, &mut record, &event).await;
    assert_eq!(record.retained().minor(), 599, "counted once");

    let update = gateway
        .refund(&record, &refund_of("r2", money(599, "USD")))
        .await
        .unwrap();
    record.apply(&update).unwrap();
    assert_eq!(record.status(), PaymentStatus::Refunded);
}

#[tokio::test]
async fn disputes() {
    for (outcome, expected, kept) in [
        ("RESOLVED_SELLER_FAVOUR", PaymentStatus::ChargebackWon, 999),
        ("RESOLVED_BUYER_FAVOUR", PaymentStatus::ChargebackLost, 0),
        ("SOMETHING_NEW", PaymentStatus::Disputed, 0),
    ] {
        let (fake, gateway) = shop().await;
        let mut record = paid(&fake, &*gateway).await;
        let capture = record.payment_id().unwrap().to_owned();
        let resource = json!({ "disputed_transactions": [{ "seller_transaction_id": capture }] });
        fake.set_dispute(&capture, ("9.99", "USD"), "OPEN", "");
        let event = fake.event("CUSTOMER.DISPUTE.CREATED", resource.clone(), HOOK, now());
        deliver(&*gateway, &mut record, &event).await;
        assert_eq!(record.status(), PaymentStatus::Disputed);

        fake.set_dispute(&capture, ("9.99", "USD"), "RESOLVED", outcome);
        let event = fake.event("CUSTOMER.DISPUTE.RESOLVED", resource, HOOK, now());
        deliver(&*gateway, &mut record, &event).await;
        assert_eq!(record.status(), expected);
        assert_eq!(record.retained().minor(), kept);
    }
}

#[tokio::test]
async fn bad_webhooks_are_refused() {
    let (fake, gateway) = shop().await;
    let mut record = paid(&fake, &*gateway).await;
    let kind = "PAYMENT.CAPTURE.COMPLETED";
    let resource = captured(&fake, &record);
    let good = fake.event(kind, resource.clone(), HOOK, now());

    let mut changed = good.clone();
    changed.body.push(b' ');
    let refused = [
        changed,
        fake.forged_event(kind, resource.clone(), HOOK, now()),
        fake.event(kind, resource.clone(), "WEBHOOKOTHER", now()),
        good.clone().with_header("paypal-transmission-id", "other"),
        good.clone().with_header("paypal-auth-algo", "MD5withRSA"),
    ];
    for webhook in &refused {
        assert_eq!(
            refusal(&*gateway, webhook).await,
            WebhookError::NotAuthentic
        );
    }
    for time in [now() - 4 * 24 * 3600, now() + 3600] {
        let old = fake.event(kind, resource.clone(), HOOK, time);
        assert_eq!(
            refusal(&*gateway, &old).await,
            WebhookError::OutsideTolerance
        );
    }

    let previous = fake.event(kind, resource, "WEBHOOKOLD", now());
    deliver(&*gateway, &mut record, &previous).await;
    assert_eq!(
        deliver(&*gateway, &mut record, &previous).await,
        [Outcome::Replayed]
    );
}

#[tokio::test]
async fn certificates_come_only_from_paypal() {
    let (fake, gateway) = shop().await;
    let stranger = FakePayPal::run().await;
    let good = fake.event(
        "CHECKOUT.ORDER.APPROVED",
        json!({ "id": "ORDER1" }),
        HOOK,
        now(),
    );
    let host = fake.base_url().trim_start_matches("http://").to_owned();
    for address in [
        format!("{}/v1/notifications/certs/CERT-fake-1", stranger.base_url()),
        format!("http://user@{host}/v1/notifications/certs/CERT-fake-1"),
        format!("http://{host}/v1/notifications/certs/../../x"),
        format!("http://{host}/v1/notifications/certs/CERT-fake-1?next=x"),
        "file:///etc/passwd".into(),
        // Ended the whole process with url 2.5.8 (RUSTSEC-2026-0592).
        format!("{}https://example.com/", "blob:".repeat(20_000)),
    ] {
        let webhook = good.clone().with_header("paypal-cert-url", &address);
        assert_eq!(
            refusal(&*gateway, &webhook).await,
            WebhookError::NotAuthentic,
            "{address}"
        );
    }
    assert!(stranger.received().is_empty());
    assert!(fake.received().is_empty());

    // If the store is down the notice is neither accepted nor lost.
    fake.fail_next(vec![Fault::Refuse(503); 3]);
    let error = refusal(&*gateway, &good).await;
    assert_eq!(error.http_status(), 503);
}

#[tokio::test]
async fn a_withdrawn_token_is_renewed_once() {
    let (fake, gateway) = shop().await;
    let mut record = open(&*gateway, "u1-order", money(999, "USD")).await;
    fake.withdraw_token();
    refresh(&*gateway, &mut record).await;
    let logins = fake
        .received()
        .iter()
        .filter(|request| request.path == "/v1/oauth2/token")
        .count();
    assert_eq!(logins, 2);
}

#[tokio::test]
async fn whole_amounts_for_currencies_without_decimals() {
    let (fake, gateway) = shop().await;
    // PayPal takes the forint without decimals, although it has two.
    open(&*gateway, "u1-forint", money(50_000, "HUF")).await;
    let sent: Value = serde_json::from_slice(&fake.received().last().unwrap().body).unwrap();
    assert_eq!(sent["purchase_units"][0]["amount"]["value"], "500");
    assert!(!gateway.supports(money(50_050, "HUF")));
    assert!(!gateway.supports(money(1000, "KWD")));
}
