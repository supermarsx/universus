//! One player, one shop and any of the four local gateways.
#![allow(dead_code)]

use std::time::{SystemTime, UNIX_EPOCH};

use adapter_provider_payments::fake::{
    FakeAdyen, FakeMollie, FakePayPal, FakeStripe, Fault, SignedWebhook,
};
use adapter_provider_payments::{Gateways, Locale, Provider};
use platform_db::{
    receive_payment_webhook, AccountCreateInput, Database, PaymentCheckout, PaymentOrderInput,
    PurchaseError, WebhookRefusal,
};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tokio_postgres::Client;

pub const SITE: &str = "http://localhost:8080";
const STRIPE: &str = "whsec_current";
const PAYPAL: &str = "WEBHOOKNEW";

pub enum Bank {
    Stripe(FakeStripe),
    PayPal(FakePayPal),
    Adyen(FakeAdyen),
    Mollie(FakeMollie),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dispute {
    Open,
    Won,
    Lost,
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn decimal(minor: i64) -> String {
    format!("{}.{:02}", minor / 100, minor % 100)
}

impl Bank {
    pub async fn open(provider: Provider) -> Self {
        match provider {
            Provider::Stripe => Self::Stripe(FakeStripe::run().await),
            Provider::PayPal => Self::PayPal(FakePayPal::run().await),
            Provider::Adyen => Self::Adyen(FakeAdyen::run().await),
            Provider::Mollie => Self::Mollie(FakeMollie::run().await),
        }
    }

    pub fn provider(&self) -> Provider {
        match self {
            Self::Stripe(_) => Provider::Stripe,
            Self::PayPal(_) => Provider::PayPal,
            Self::Adyen(_) => Provider::Adyen,
            Self::Mollie(_) => Provider::Mollie,
        }
    }

    pub fn settings(&self) -> Vec<(String, String)> {
        match self {
            Self::Stripe(fake) => fake.settings(),
            Self::PayPal(fake) => fake.settings(),
            Self::Adyen(fake) => fake.settings(),
            Self::Mollie(fake) => fake.settings(),
        }
    }

    pub fn gateways(&self) -> Gateways {
        let settings = self.settings();
        Gateways::from_settings(
            |name| {
                Ok(settings
                    .iter()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.clone()))
            },
            "test",
        )
    }

    pub fn fail_next(&self, fault: Fault, times: usize) {
        let faults = std::iter::repeat_n(fault, times);
        match self {
            Self::Stripe(fake) => fake.fail_next(faults),
            Self::PayPal(fake) => fake.fail_next(faults),
            Self::Adyen(fake) => fake.fail_next(faults),
            Self::Mollie(fake) => fake.fail_next(faults),
        }
    }

    /// The buyer pays `minor` dollar cents on the gateway's page. Returns the
    /// gateway's notice.
    pub fn pay(&self, order: &Order, minor: i64) -> SignedWebhook {
        self.pay_in(order, minor, "USD")
    }

    pub fn pay_in(&self, order: &Order, minor: i64, currency: &str) -> SignedWebhook {
        let checkout = &order.checkout;
        let is_other = minor != order.amount || currency != "USD";
        match self {
            Self::Stripe(fake) => {
                fake.finish(checkout, "paid", "succeeded");
                if is_other {
                    fake.set_session(checkout, "amount_total", json!(minor));
                    fake.set_session(checkout, "currency", json!(currency.to_lowercase()));
                }
                fake.session_event("checkout.session.completed", checkout, STRIPE, now())
            }
            Self::PayPal(fake) => {
                if is_other {
                    fake.set_order(
                        checkout,
                        "/purchase_units/0/amount",
                        json!({ "value": decimal(minor), "currency_code": currency }),
                    );
                }
                fake.set_order(checkout, "/status", json!("APPROVED"));
                fake.event(
                    "CHECKOUT.ORDER.APPROVED",
                    json!({ "id": checkout }),
                    PAYPAL,
                    now(),
                )
            }
            Self::Adyen(fake) => {
                if !is_other {
                    fake.set_link_status(checkout, "completed");
                }
                let paid = FakeAdyen::item(
                    "AUTHORISATION",
                    true,
                    &adyen_payment(order),
                    "",
                    &order.reference,
                    (minor, currency),
                    now(),
                );
                FakeAdyen::webhook(vec![paid], FakeAdyen::CURRENT_KEY)
            }
            Self::Mollie(fake) => {
                fake.set_payment(checkout, "status", json!("paid"));
                if is_other {
                    fake.set_payment(
                        checkout,
                        "amount",
                        json!({ "value": decimal(minor), "currency": currency }),
                    );
                }
                fake.webhook(checkout)
            }
        }
    }

    /// The gateway confirms the `number`th refund of the shop, which was made
    /// for `order`.
    pub fn refunded(&self, order: &Order, payment: &str, number: u32, minor: i64) -> SignedWebhook {
        match self {
            Self::Stripe(fake) => {
                fake.set_refund_status(&format!("re_{number}"), "succeeded");
                fake.payment_event("refund.updated", payment, STRIPE, now())
            }
            Self::PayPal(fake) => fake.event(
                "PAYMENT.CAPTURE.REFUNDED",
                json!({
                    "id": format!("REFUND{number}"),
                    "links": [{ "rel": "up",
                        "href": format!("{}/v2/payments/captures/{payment}", fake.base_url()) }],
                }),
                PAYPAL,
                now(),
            ),
            Self::Adyen(fake) => {
                let item = FakeAdyen::item(
                    "REFUND",
                    true,
                    &format!("REFUND{number:010}"),
                    payment,
                    &fake.last_refund_reference(),
                    (minor, "USD"),
                    now(),
                );
                FakeAdyen::webhook(vec![item], FakeAdyen::CURRENT_KEY)
            }
            Self::Mollie(fake) => {
                fake.set_refund_status(payment, &format!("re_{number}"), "refunded");
                let _ = order;
                fake.webhook(payment)
            }
        }
    }

    pub fn dispute(&self, order: &Order, payment: &str, state: Dispute) -> SignedWebhook {
        match self {
            Self::Stripe(fake) => {
                let (status, kind) = match state {
                    Dispute::Open => ("needs_response", "charge.dispute.created"),
                    Dispute::Won => ("won", "charge.dispute.closed"),
                    Dispute::Lost => ("lost", "charge.dispute.closed"),
                };
                fake.set_dispute(payment, order.amount, status);
                fake.payment_event(kind, payment, STRIPE, now())
            }
            Self::PayPal(fake) => {
                let (status, outcome, kind) = match state {
                    Dispute::Open => ("OPEN", "", "CUSTOMER.DISPUTE.CREATED"),
                    Dispute::Won => (
                        "RESOLVED",
                        "RESOLVED_SELLER_FAVOUR",
                        "CUSTOMER.DISPUTE.RESOLVED",
                    ),
                    Dispute::Lost => (
                        "RESOLVED",
                        "RESOLVED_BUYER_FAVOUR",
                        "CUSTOMER.DISPUTE.RESOLVED",
                    ),
                };
                fake.set_dispute(payment, (&decimal(order.amount), "USD"), status, outcome);
                fake.event(
                    kind,
                    json!({ "disputed_transactions": [{ "seller_transaction_id": payment }] }),
                    PAYPAL,
                    now(),
                )
            }
            Self::Adyen(_) => {
                let kind = match state {
                    Dispute::Open => "CHARGEBACK",
                    Dispute::Won => "CHARGEBACK_REVERSED",
                    Dispute::Lost => "SECOND_CHARGEBACK",
                };
                let item = FakeAdyen::item(
                    kind,
                    true,
                    &format!("DISPUTE{payment}"),
                    payment,
                    &order.reference,
                    (order.amount, "USD"),
                    now(),
                );
                FakeAdyen::webhook(vec![item], FakeAdyen::CURRENT_KEY)
            }
            Self::Mollie(fake) => {
                // A chargeback at Mollie counts as lost until it is reversed.
                let reversed = (state == Dispute::Won).then_some("2026-12-22T10:00:00+00:00");
                fake.set_chargeback(payment, reversed);
                fake.webhook(payment)
            }
        }
    }
}

fn adyen_payment(order: &Order) -> String {
    format!("PSP{:013}", order.id)
}

/// An order with an open page at the gateway.
#[derive(Debug, Clone)]
pub struct Order {
    pub id: i64,
    pub reference: String,
    pub checkout: String,
    pub amount: i64,
}

pub struct Shop {
    pub db: TestDatabase,
    pub client: Client,
    pub database: Database,
    pub bank: Bank,
    pub gateways: Gateways,
    pub user_id: i32,
    pub universe_id: i64,
}

pub async fn sign_up(database: &Database, client: &Client, name: &str) -> (i32, i64) {
    let account = database
        .register_account_with_starting_state(AccountCreateInput {
            username: name.to_string(),
            email: format!("{}@example.test", name.to_ascii_lowercase()),
            password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
        })
        .await
        .expect("register player");
    let user_id = account.id.parse().unwrap();
    platform_testkit::verify_address(client, user_id).await;
    (user_id, account.universe_id.unwrap())
}

pub fn order_input(provider: Provider, command: &str, pack: &str) -> PaymentOrderInput {
    PaymentOrderInput {
        command_id: command.to_string(),
        pack: pack.to_string(),
        currency: "USD".to_string(),
        provider,
        country: "PT".to_string(),
        accepts_terms: true,
        accepts_immediate_delivery: true,
        is_old_enough: true,
        locale: Locale::PtPt,
    }
}

impl Shop {
    pub async fn open(provider: Provider) -> Self {
        let db = TestDatabase::create().await;
        let client = db.client().await;
        let database = db.database();
        let (user_id, universe_id) = sign_up(&database, &client, "Buyer").await;
        let bank = Bank::open(provider).await;
        let gateways = bank.gateways();
        Self {
            db,
            client,
            database,
            bank,
            gateways,
            user_id,
            universe_id,
        }
    }

    pub async fn try_order(
        &self,
        command: &str,
        pack: &str,
    ) -> Result<PaymentCheckout, PurchaseError> {
        self.database
            .create_payment_order(
                &self.gateways,
                SITE,
                "shard-test",
                self.user_id,
                &order_input(self.bank.provider(), command, pack),
            )
            .await
    }

    /// An order for 500 Dark Matter at 2.99 USD.
    pub async fn order(&self, command: &str) -> Order {
        let checkout = self.try_order(command, "dm-500").await.expect("an order");
        assert_eq!(checkout.order.status, "pending");
        assert!(checkout.redirect_url.is_some());
        self.stored(checkout.order.id).await
    }

    pub async fn stored(&self, id: i64) -> Order {
        let row = self
            .client
            .query_one(
                "SELECT reference, COALESCE(checkout_id, ''), amount_minor
                 FROM payment_orders WHERE id = $1",
                &[&id],
            )
            .await
            .unwrap();
        Order {
            id,
            reference: row.get(0),
            checkout: row.get(1),
            amount: row.get(2),
        }
    }

    pub async fn deliver(&self, webhook: &SignedWebhook) -> Result<(), WebhookRefusal> {
        receive_payment_webhook(
            std::slice::from_ref(&self.database),
            &self.gateways,
            self.bank.provider(),
            webhook.request(),
        )
        .await
    }

    /// Pays the full price and delivers the notice.
    pub async fn buy(&self, command: &str) -> (Order, String) {
        let order = self.order(command).await;
        self.deliver(&self.bank.pay(&order, order.amount))
            .await
            .unwrap();
        let payment = self
            .client
            .query_one(
                "SELECT payment_id FROM payment_orders WHERE id = $1 AND status = 'paid'",
                &[&order.id],
            )
            .await
            .expect("a paid order")
            .get(0);
        (order, payment)
    }

    /// Requests a refund as the admin interface does, and carries it out.
    pub async fn refund(&self, order: &Order, minor: i64) {
        let refund: i64 = self
            .client
            .query_one(
                "INSERT INTO payment_refunds (order_id, amount_minor, reason)
                 VALUES ($1, $2, 'test') RETURNING id",
                &[&order.id, &minor],
            )
            .await
            .unwrap()
            .get(0);
        self.database
            .send_payment_refund(&self.gateways, refund)
            .await
            .expect("the refund is sent");
    }

    pub async fn number(&self, sql: &str) -> i64 {
        self.client.query_one(sql, &[]).await.unwrap().get(0)
    }

    /// The balance, after checking that it equals the sum of the ledger.
    pub async fn balance(&self) -> i64 {
        balance(&self.client, self.user_id).await
    }

    pub async fn status(&self, order: &Order) -> String {
        self.database
            .payment_order(self.user_id, order.id)
            .await
            .unwrap()
            .status
    }

    /// The stored status, whoever the buyer is.
    pub async fn status_of(&self, order: i64) -> String {
        self.client
            .query_one("SELECT status FROM payment_orders WHERE id = $1", &[&order])
            .await
            .unwrap()
            .get(0)
    }

    /// How many orders could still be paid at the gateway.
    pub async fn payable(&self) -> i64 {
        self.number("SELECT COUNT(*) FROM payment_orders WHERE can_be_paid")
            .await
    }

    pub async fn work(&self) -> platform_db::PaymentWork {
        self.database
            .run_payment_work(&self.gateways, std::time::Duration::from_secs(20))
            .await
            .expect("a pass of the scheduler")
    }

    /// Lets everything that waits for a later time happen now.
    pub async fn make_due(&self) {
        self.client
            .batch_execute(
                "UPDATE payment_events SET next_attempt_at = now() WHERE processed_at IS NULL;
                 UPDATE payment_refunds SET next_attempt_at = now() WHERE state = 'requested';
                 UPDATE payment_orders SET next_check_at = now() WHERE next_check_at IS NOT NULL;",
            )
            .await
            .unwrap();
    }
}

pub async fn balance(client: &Client, user_id: i32) -> i64 {
    let row = client
        .query_one(
            "SELECT player.dark_matter::BIGINT, COALESCE(SUM(entry.amount), 0)::BIGINT,
                    (SELECT balance_after::BIGINT FROM dark_matter_ledger
                     WHERE user_id = player.id ORDER BY id DESC LIMIT 1)
             FROM users AS player
             LEFT JOIN dark_matter_ledger AS entry ON entry.user_id = player.id
             WHERE player.id = $1 GROUP BY player.id",
            &[&user_id],
        )
        .await
        .unwrap();
    let balance = row.get(0);
    assert_eq!(balance, row.get::<_, i64>(1), "balance and sum of entries");
    assert_eq!(Some(balance), row.get(2), "balance and last entry");
    balance
}

/// Runs a test against each of the four gateways.
pub async fn at_every_gateway<F, Run>(run: Run)
where
    Run: Fn(Shop) -> F,
    F: std::future::Future<Output = ()>,
{
    for provider in Provider::ALL {
        eprintln!("--- {provider}");
        run(Shop::open(provider).await).await;
    }
}

pub fn text_of(value: &Value) -> String {
    value.to_string()
}

/// Runs them at the same time.
pub async fn futures_join<T>(
    futures: impl Iterator<Item = impl std::future::Future<Output = T>>,
) -> Vec<T> {
    let mut futures: Vec<_> = futures.map(Box::pin).collect();
    let mut results: Vec<Option<T>> = futures.iter().map(|_| None).collect();
    std::future::poll_fn(|context| {
        let mut waits = false;
        for (future, result) in futures.iter_mut().zip(&mut results) {
            if result.is_none() {
                match future.as_mut().poll(context) {
                    std::task::Poll::Ready(value) => *result = Some(value),
                    std::task::Poll::Pending => waits = true,
                }
            }
        }
        if waits {
            std::task::Poll::Pending
        } else {
            std::task::Poll::Ready(())
        }
    })
    .await;
    results.into_iter().flatten().collect()
}
