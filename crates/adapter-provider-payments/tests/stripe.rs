mod common;

use adapter_provider_payments::fake::{FakeStripe, Fault};
use adapter_provider_payments::*;
use common::*;
use serde_json::json;

const SECRET: &str = "whsec_current";

async fn shop() -> (FakeStripe, std::sync::Arc<dyn PaymentGateway>) {
    let fake = FakeStripe::run().await;
    let gateway = gateway(Provider::Stripe, &fake.settings());
    (fake, gateway)
}

async fn paid(fake: &FakeStripe, gateway: &dyn PaymentGateway) -> PaymentRecord {
    let mut record = open(gateway, "u1-order", money(999, "USD")).await;
    let session = record.checkout_id().unwrap().to_owned();
    fake.finish(&session, "paid", "succeeded");
    let event = fake.session_event("checkout.session.completed", &session, SECRET, now());
    deliver(gateway, &mut record, &event).await;
    assert_eq!(record.status(), PaymentStatus::Paid);
    assert_eq!(record.retained(), money(999, "USD"));
    record
}

#[tokio::test]
async fn pay_and_deliver_ten_times() {
    let (fake, gateway) = shop().await;
    let mut record = open(&*gateway, "u1-order", money(999, "USD")).await;
    let session = record.checkout_id().unwrap().to_owned();
    fake.finish(&session, "paid", "succeeded");
    let event = fake.session_event("checkout.session.completed", &session, SECRET, now());
    let mut changes = 0;
    for _ in 0..10 {
        for outcome in deliver(&*gateway, &mut record, &event).await {
            changes += usize::from(matches!(outcome, Outcome::Changed { .. }));
        }
    }
    assert_eq!(changes, 1);
    assert_eq!(record.status(), PaymentStatus::Paid);
    assert!(record.attention().is_empty());
}

#[tokio::test]
async fn slow_payment_then_failure() {
    let (fake, gateway) = shop().await;
    let mut record = open(&*gateway, "u1-order", money(999, "EUR")).await;
    let session = record.checkout_id().unwrap().to_owned();
    fake.finish(&session, "unpaid", "processing");
    let event = fake.session_event("checkout.session.completed", &session, SECRET, now());
    deliver(&*gateway, &mut record, &event).await;
    assert_eq!(record.status(), PaymentStatus::Pending);
    assert_eq!(record.retained().minor(), 0);

    fake.finish(&session, "unpaid", "requires_payment_method");
    let event = fake.session_event(
        "checkout.session.async_payment_failed",
        &session,
        SECRET,
        now(),
    );
    deliver(&*gateway, &mut record, &event).await;
    assert_eq!(record.status(), PaymentStatus::Failed);
}

#[tokio::test]
async fn cancel_and_expire() {
    let (fake, gateway) = shop().await;
    let mut record = open(&*gateway, "u1-order", money(999, "USD")).await;
    let update = gateway.cancel_checkout(&record).await.unwrap();
    record.apply(&update).unwrap();
    assert_eq!(record.status(), PaymentStatus::Cancelled);

    let mut record = open(&*gateway, "u1-other", money(999, "USD")).await;
    let session = record.checkout_id().unwrap().to_owned();
    fake.set_session(&session, "status", json!("expired"));
    let event = fake.session_event("checkout.session.expired", &session, SECRET, now());
    deliver(&*gateway, &mut record, &event).await;
    assert_eq!(record.status(), PaymentStatus::Expired);

    let record = paid(&fake, &*gateway).await;
    assert!(matches!(
        gateway.cancel_checkout(&record).await,
        Err(PaymentError::NotAllowedNow(_))
    ));
}

#[tokio::test]
async fn partial_refund_full_refund_and_a_refund_that_fails_later() {
    let (fake, gateway) = shop().await;
    let mut record = paid(&fake, &*gateway).await;
    let payment = record.payment_id().unwrap().to_owned();

    let part = refund_of("r1", money(400, "USD"));
    let update = gateway.refund(&record, &part).await.unwrap();
    record.apply(&update).unwrap();
    // Not confirmed yet, but no longer available for another refund.
    assert_eq!(record.status(), PaymentStatus::Paid);
    assert_eq!(record.refundable().minor(), 599);

    fake.set_refund_status("re_1", "succeeded");
    let event = fake.payment_event("refund.updated", &payment, SECRET, now());
    deliver(&*gateway, &mut record, &event).await;
    assert_eq!(record.status(), PaymentStatus::PartlyRefunded);
    assert_eq!(record.retained().minor(), 599);

    let sent = fake.received().len();
    assert_eq!(
        gateway
            .refund(&record, &refund_of("r2", money(600, "USD")))
            .await
            .unwrap_err(),
        PaymentError::RefundExceedsPayment
    );
    assert_eq!(fake.received().len(), sent, "nothing may be sent");

    let rest = refund_of("r2", money(599, "USD"));
    let update = gateway.refund(&record, &rest).await.unwrap();
    record.apply(&update).unwrap();
    fake.set_refund_status("re_2", "succeeded");
    refresh(&*gateway, &mut record).await;
    assert_eq!(record.status(), PaymentStatus::Refunded);
    assert_eq!(record.retained().minor(), 0);

    fake.set_refund_status("re_2", "failed");
    let event = fake.payment_event("refund.failed", &payment, SECRET, now());
    deliver(&*gateway, &mut record, &event).await;
    assert_eq!(record.status(), PaymentStatus::PartlyRefunded);
    assert_eq!(record.retained().minor(), 599);
}

#[tokio::test]
async fn dispute_won_and_lost() {
    for (result, status, kept) in [
        ("won", PaymentStatus::ChargebackWon, 999),
        ("lost", PaymentStatus::ChargebackLost, 0),
    ] {
        let (fake, gateway) = shop().await;
        let mut record = paid(&fake, &*gateway).await;
        let payment = record.payment_id().unwrap().to_owned();
        fake.set_dispute(&payment, 999, "needs_response");
        let event = fake.payment_event("charge.dispute.created", &payment, SECRET, now());
        deliver(&*gateway, &mut record, &event).await;
        assert_eq!(record.status(), PaymentStatus::Disputed);
        assert_eq!(record.retained().minor(), 0);

        fake.set_dispute(&payment, 999, result);
        let event = fake.payment_event("charge.dispute.closed", &payment, SECRET, now());
        deliver(&*gateway, &mut record, &event).await;
        assert_eq!(record.status(), status);
        assert_eq!(record.retained().minor(), kept);
    }
}

#[tokio::test]
async fn bad_webhooks_are_refused() {
    let (fake, gateway) = shop().await;
    let mut record = open(&*gateway, "u1-order", money(999, "USD")).await;
    let session = record.checkout_id().unwrap().to_owned();
    let kind = "checkout.session.completed";
    let good = fake.session_event(kind, &session, SECRET, now());

    let mut changed = good.clone();
    let text = String::from_utf8(changed.body).unwrap();
    changed.body = text.replace("999", "998").into_bytes();
    assert_eq!(
        refusal(&*gateway, &changed).await,
        WebhookError::NotAuthentic
    );
    let wrong_key = fake.session_event(kind, &session, "whsec_other", now());
    assert_eq!(
        refusal(&*gateway, &wrong_key).await,
        WebhookError::NotAuthentic
    );
    for time in [now() - 400, now() + 400] {
        let old = fake.session_event(kind, &session, SECRET, time);
        assert_eq!(
            refusal(&*gateway, &old).await,
            WebhookError::OutsideTolerance
        );
    }
    let mut unsigned = good.clone();
    unsigned.headers.clear();
    assert!(matches!(
        refusal(&*gateway, &unsigned).await,
        WebhookError::Malformed(_)
    ));

    // The secret that is being replaced still works; a replay does nothing.
    let previous = fake.session_event(kind, &session, "whsec_previous", now());
    deliver(&*gateway, &mut record, &previous).await;
    assert_eq!(
        deliver(&*gateway, &mut record, &previous).await,
        [Outcome::Replayed]
    );
}

#[tokio::test]
async fn amounts_and_states_from_the_gateway_are_not_trusted_blindly() {
    let (fake, gateway) = shop().await;
    let mut record = open(&*gateway, "u1-order", money(999, "USD")).await;
    let session = record.checkout_id().unwrap().to_owned();

    fake.set_session(&session, "payment_status", json!("brand_new_state"));
    refresh(&*gateway, &mut record).await;
    assert_eq!(record.status(), PaymentStatus::Pending);
    assert!(unknown(&record));

    fake.finish(&session, "paid", "succeeded");
    fake.set_session(&session, "amount_total", json!(1));
    refresh(&*gateway, &mut record).await;
    assert_eq!(record.status(), PaymentStatus::Pending);
    assert_eq!(record.retained().minor(), 0);
    assert!(record.attention().contains(&Attention::AmountMismatch));

    fake.set_session(&session, "livemode", json!(true));
    assert!(matches!(
        gateway.refresh(&record).await,
        Err(PaymentError::UnexpectedResponse { .. })
    ));
}

#[tokio::test]
async fn currencies_without_decimals() {
    let (fake, gateway) = shop().await;
    open(&*gateway, "u1-yen", money(500, "JPY")).await;
    // Stripe wants the króna with two decimals although it has none.
    open(&*gateway, "u1-krona", money(500, "ISK")).await;
    let sent: Vec<_> = fake
        .received()
        .iter()
        .map(|request| {
            url::form_urlencoded::parse(&request.body)
                .find(|(name, _)| name == "line_items[0][price_data][unit_amount]")
                .unwrap()
                .1
                .into_owned()
        })
        .collect();
    assert_eq!(sent, ["500", "50000"]);
    assert!(!gateway.supports(money(1000, "KWD")));
    assert_eq!(
        gateway
            .create_checkout(&request("u1-dinar", money(1000, "KWD")))
            .await
            .unwrap_err(),
        PaymentError::UnsupportedCurrency
    );
}

#[tokio::test]
async fn repeats_are_bounded_and_use_one_key() {
    let (fake, gateway) = shop().await;
    // The first answer is lost after the work was done.
    fake.fail_next([Fault::WorkThenFail, Fault::Refuse(503)]);
    let checkout = gateway
        .create_checkout(&request("u1-order", money(999, "USD")))
        .await
        .unwrap();
    assert_eq!(checkout.checkout_id, "cs_test_1", "no second checkout");
    let keys: Vec<_> = fake
        .received()
        .iter()
        .map(|request| request.headers["idempotency-key"].clone())
        .collect();
    assert_eq!(keys.len(), 3);
    assert!(keys.iter().all(|key| *key == keys[0]));

    fake.fail_next(vec![Fault::Refuse(500); 10]);
    assert_eq!(
        gateway
            .create_checkout(&request("u1-other", money(999, "USD")))
            .await
            .unwrap_err(),
        PaymentError::Unavailable {
            provider: Provider::Stripe,
            outcome_unknown: true
        }
    );
    assert_eq!(fake.received().len(), 6);
}

#[tokio::test]
async fn a_hanging_gateway_is_given_up() {
    let (fake, gateway) = shop().await;
    fake.fail_next([Fault::WorkThenHang]);
    let start = std::time::Instant::now();
    let checkout = gateway
        .create_checkout(&request("u1-order", money(999, "USD")))
        .await
        .unwrap();
    assert_eq!(checkout.checkout_id, "cs_test_1");
    let seconds = start.elapsed().as_secs();
    assert!((9..20).contains(&seconds), "{seconds}");
}

#[tokio::test]
async fn redirects_and_foreign_pages_are_refused() {
    let (fake, gateway) = shop().await;
    let other = FakeStripe::run().await;
    fake.fail_next([Fault::Redirect(format!("{}/v1/x", other.base_url()))]);
    let order = request("u1-order", money(999, "USD"));
    assert!(matches!(
        gateway.create_checkout(&order).await,
        Err(PaymentError::UnexpectedResponse { .. })
    ));
    assert!(other.received().is_empty());

    fake.fail_next([Fault::Answer(json!({
        "id": "cs_1", "livemode": false, "amount_total": 999, "currency": "usd",
        "url": "https://checkout.stripe.com.evil.example/pay",
    }))]);
    assert!(matches!(
        gateway.create_checkout(&order).await,
        Err(PaymentError::UnexpectedResponse { .. })
    ));

    fake.fail_next([Fault::Answer(json!({ "x": "y".repeat(3 * 1024 * 1024) }))]);
    assert!(matches!(
        gateway.create_checkout(&order).await,
        Err(PaymentError::UnexpectedResponse { .. })
    ));
}
