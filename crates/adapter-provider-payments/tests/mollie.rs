mod common;

use adapter_provider_payments::fake::{FakeMollie, Fault, SignedWebhook};
use adapter_provider_payments::*;
use common::*;
use serde_json::{json, Value};

async fn shop() -> (FakeMollie, std::sync::Arc<dyn PaymentGateway>) {
    let fake = FakeMollie::run().await;
    let gateway = gateway(Provider::Mollie, &fake.settings());
    (fake, gateway)
}

async fn paid(fake: &FakeMollie, gateway: &dyn PaymentGateway) -> PaymentRecord {
    let mut record = open(gateway, "u1-order", money(999, "EUR")).await;
    let payment = record.checkout_id().unwrap().to_owned();
    fake.set_payment(&payment, "status", json!("paid"));
    deliver(gateway, &mut record, &fake.webhook(&payment)).await;
    assert_eq!(record.status(), PaymentStatus::Paid);
    record
}

#[tokio::test]
async fn pay_and_deliver_ten_times() {
    let (fake, gateway) = shop().await;
    let mut record = paid(&fake, &*gateway).await;
    let webhook = fake.webhook(record.checkout_id().unwrap());
    for _ in 0..10 {
        assert_eq!(
            deliver(&*gateway, &mut record, &webhook).await,
            [Outcome::Unchanged]
        );
    }
    assert_eq!(record.retained(), money(999, "EUR"));
}

#[tokio::test]
async fn payment_states() {
    for (state, expected, flagged) in [
        ("open", PaymentStatus::Pending, false),
        ("pending", PaymentStatus::Pending, false),
        ("authorized", PaymentStatus::Pending, false),
        ("failed", PaymentStatus::Failed, false),
        ("canceled", PaymentStatus::Cancelled, false),
        ("expired", PaymentStatus::Expired, false),
        ("brand_new", PaymentStatus::Pending, true),
    ] {
        let (fake, gateway) = shop().await;
        let mut record = open(&*gateway, "u1-order", money(999, "EUR")).await;
        let payment = record.checkout_id().unwrap().to_owned();
        fake.set_payment(&payment, "status", json!(state));
        deliver(&*gateway, &mut record, &fake.webhook(&payment)).await;
        assert_eq!(record.status(), expected, "{state}");
        assert_eq!(record.retained().minor(), 0);
        assert_eq!(unknown(&record), flagged, "{state}");
    }
}

/// Mollie signs nothing. So a webhook may say what it likes: only Mollie's own
/// answer counts.
#[tokio::test]
async fn forged_webhooks_achieve_nothing() {
    let (fake, gateway) = shop().await;
    let mut record = open(&*gateway, "u1-order", money(999, "EUR")).await;
    let payment = record.checkout_id().unwrap().to_owned();

    let mut forged = fake.webhook(&payment);
    forged
        .body
        .extend_from_slice(b"&status=paid&amount=1000000");
    deliver(&*gateway, &mut record, &forged).await;
    assert_eq!(record.status(), PaymentStatus::Pending);

    // Unknown ids are answered with 200, so nobody can probe for real ones.
    assert!(deliver(&*gateway, &mut record, &fake.webhook("tr_unknown"))
        .await
        .is_empty());

    for body in [
        "",
        "id=",
        "id=tr_1&id=tr_2",
        "id=tr_1/../../refunds",
        "id=tr_1%3Fx",
        "id=ord_1",
        "{\"id\":\"tr_1\"}",
    ] {
        let webhook = SignedWebhook {
            headers: vec![],
            body: body.as_bytes().to_vec(),
        };
        assert!(
            matches!(
                refusal(&*gateway, &webhook).await,
                WebhookError::Malformed(_)
            ),
            "{body}"
        );
    }

    // The amount is compared with the order, whatever Mollie says.
    fake.set_payment(&payment, "status", json!("paid"));
    fake.set_payment(
        &payment,
        "amount",
        json!({ "value": "0.01", "currency": "EUR" }),
    );
    refresh(&*gateway, &mut record).await;
    assert_eq!(record.retained().minor(), 0);
    assert!(record.attention().contains(&Attention::AmountMismatch));
    fake.set_payment(&payment, "mode", json!("live"));
    assert!(gateway.refresh(&record).await.is_err());
}

#[tokio::test]
async fn cancel() {
    let (fake, gateway) = shop().await;
    let mut record = open(&*gateway, "u1-order", money(999, "EUR")).await;
    let update = gateway.cancel_checkout(&record).await.unwrap();
    record.apply(&update).unwrap();
    assert_eq!(record.status(), PaymentStatus::Cancelled);

    let record = paid(&fake, &*gateway).await;
    assert!(matches!(
        gateway.cancel_checkout(&record).await,
        Err(PaymentError::NotAllowedNow(_))
    ));
}

#[tokio::test]
async fn refunds() {
    let (fake, gateway) = shop().await;
    let mut record = paid(&fake, &*gateway).await;
    let payment = record.checkout_id().unwrap().to_owned();
    let update = gateway
        .refund(&record, &refund_of("r1", money(400, "EUR")))
        .await
        .unwrap();
    record.apply(&update).unwrap();
    assert_eq!(record.status(), PaymentStatus::Paid);

    fake.set_refund_status(&payment, "re_1", "refunded");
    deliver(&*gateway, &mut record, &fake.webhook(&payment)).await;
    assert_eq!(record.status(), PaymentStatus::PartlyRefunded);
    assert_eq!(record.retained().minor(), 599);

    fake.set_refund_status(&payment, "re_1", "failed");
    deliver(&*gateway, &mut record, &fake.webhook(&payment)).await;
    assert_eq!(record.status(), PaymentStatus::Paid);
}

#[tokio::test]
async fn an_uncertain_refund_is_not_repeated() {
    let (fake, gateway) = shop().await;
    let record = paid(&fake, &*gateway).await;
    let sent = fake.received().len();
    let refund = refund_of("r1", money(400, "EUR"));
    fake.fail_next([Fault::WorkThenFail]);
    assert_eq!(
        gateway.refund(&record, &refund).await.unwrap_err(),
        PaymentError::Unavailable {
            provider: Provider::Mollie,
            outcome_unknown: true
        }
    );
    assert_eq!(fake.received().len(), sent + 1);
    // The caller repeats it on purpose: the same key finds the first refund.
    let mut record = record;
    let update = gateway.refund(&record, &refund).await.unwrap();
    record.apply(&update).unwrap();
    refresh(&*gateway, &mut record).await;
    assert_eq!(record.refunds().len(), 1);
}

#[tokio::test]
async fn a_refund_without_details_is_an_error() {
    let (fake, gateway) = shop().await;
    let record = paid(&fake, &*gateway).await;
    let payment = record.checkout_id().unwrap();
    for (value, good) in [("0.00", true), ("4.00", false)] {
        let amount = json!({ "value": value, "currency": "EUR" });
        fake.set_payment(payment, "amountRefunded", amount);
        assert_eq!(gateway.refresh(&record).await.is_ok(), good);
    }
}

#[tokio::test]
async fn chargeback_and_its_reversal() {
    let (fake, gateway) = shop().await;
    let mut record = paid(&fake, &*gateway).await;
    let payment = record.checkout_id().unwrap().to_owned();
    fake.set_chargeback(&payment, None);
    deliver(&*gateway, &mut record, &fake.webhook(&payment)).await;
    assert_eq!(record.status(), PaymentStatus::ChargebackLost);
    assert_eq!(record.retained().minor(), 0);

    fake.set_chargeback(&payment, Some("2026-12-22T10:00:00+00:00"));
    deliver(&*gateway, &mut record, &fake.webhook(&payment)).await;
    assert_eq!(record.status(), PaymentStatus::ChargebackWon);
    assert_eq!(record.retained().minor(), 999);
}

#[tokio::test]
async fn whole_amounts_for_yen() {
    let (fake, gateway) = shop().await;
    open(&*gateway, "u1-yen", money(500, "JPY")).await;
    let body: Value = serde_json::from_slice(&fake.received().last().unwrap().body).unwrap();
    assert_eq!(body["amount"], json!({ "currency": "JPY", "value": "500" }));
}
