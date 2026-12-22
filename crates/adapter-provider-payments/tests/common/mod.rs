#![allow(dead_code)]

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use adapter_provider_payments::fake::SignedWebhook;
use adapter_provider_payments::*;

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

pub fn money(minor: i64, currency: &str) -> Money {
    Money::new(minor, currency.parse().unwrap()).unwrap()
}

pub fn gateway(provider: Provider, settings: &[(String, String)]) -> Arc<dyn PaymentGateway> {
    let gateways = Gateways::from_settings(
        |name| {
            Ok(settings
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone()))
        },
        "test",
    );
    gateways.get(provider).expect("the gateway is on").clone()
}

pub fn request(order: &str, amount: Money) -> CheckoutRequest {
    CheckoutRequest {
        order: order.parse().unwrap(),
        amount,
        description: "500 Dark Matter".into(),
        return_url: "https://game.example/return".parse().unwrap(),
        cancel_url: "https://game.example/cancel".parse().unwrap(),
        webhook_url: "https://game.example/webhook".parse().unwrap(),
        locale: Locale::PtPt,
        expires_at: None,
    }
}

pub fn refund_of(reference: &str, amount: Money) -> RefundRequest {
    RefundRequest {
        reference: reference.parse().unwrap(),
        amount,
    }
}

/// An order with an open checkout, as C2 would keep it.
pub async fn open(gateway: &dyn PaymentGateway, order: &str, amount: Money) -> PaymentRecord {
    let mut record = PaymentRecord::new(
        gateway.provider(),
        gateway.mode(),
        order.parse().unwrap(),
        amount,
    );
    assert_eq!(record.status(), PaymentStatus::Created);
    let checkout = gateway
        .create_checkout(&request(order, amount))
        .await
        .unwrap();
    record.attach_checkout(&checkout.checkout_id);
    assert_eq!(record.status(), PaymentStatus::Pending);
    record
}

/// Verifies, stores, resolves and applies one webhook, as C2 would.
pub async fn deliver(
    gateway: &dyn PaymentGateway,
    record: &mut PaymentRecord,
    webhook: &SignedWebhook,
) -> Vec<Outcome> {
    let notices = gateway
        .verify_webhook(webhook.request(), SystemTime::now())
        .await
        .expect("an authentic webhook");
    let mut outcomes = Vec::new();
    for notice in notices {
        let stored = serde_json::to_string(&notice).unwrap();
        assert!(!stored.contains("buyer@example.com"));
        let notice: Notice = serde_json::from_str(&stored).unwrap();
        if let Some(update) = gateway.resolve(&notice).await.unwrap() {
            outcomes.push(record.apply(&update).unwrap());
        }
    }
    outcomes
}

pub async fn refusal(gateway: &dyn PaymentGateway, webhook: &SignedWebhook) -> WebhookError {
    gateway
        .verify_webhook(webhook.request(), SystemTime::now())
        .await
        .expect_err("the webhook must be refused")
}

pub async fn refresh(gateway: &dyn PaymentGateway, record: &mut PaymentRecord) {
    let update = gateway.refresh(record).await.unwrap();
    record.apply(&update).unwrap();
}

pub fn unknown(record: &PaymentRecord) -> bool {
    record
        .attention()
        .iter()
        .any(|item| matches!(item, Attention::UnknownProviderState(_)))
}
