use std::collections::BTreeMap;
use std::sync::OnceLock;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chrono::DateTime;
use ring::signature::{RsaKeyPair, RSA_PKCS1_SHA256};
use rsa::pkcs8::EncodePrivateKey;
use serde_json::{json, Value};

use super::{text, Behaviour, Received, Reply, Server, SignedWebhook};

const TOKEN: &str = "fake_access_token";

struct Signing {
    certificate: Vec<u8>,
    key: Vec<u8>,
    /// A key that belongs to no certificate, for forged events.
    other_key: Vec<u8>,
}

/// Made once per test process, so no key is ever stored in the repository.
fn signing() -> &'static Signing {
    static SIGNING: OnceLock<Signing> = OnceLock::new();
    SIGNING.get_or_init(|| {
        let key = rsa_key();
        let pair = rcgen::KeyPair::from_pkcs8_der_and_sign_algo(
            &key.as_slice().into(),
            &rcgen::PKCS_RSA_SHA256,
        )
        .expect("a new RSA key signs certificates");
        let certificate = rcgen::CertificateParams::new(vec!["fake.paypal.test".to_owned()])
            .and_then(|parameters| parameters.self_signed(&pair))
            .expect("a certificate for the fake");
        Signing {
            certificate: certificate.pem().into_bytes(),
            key,
            other_key: rsa_key(),
        }
    })
}

fn rsa_key() -> Vec<u8> {
    rsa::RsaPrivateKey::new(&mut rand::thread_rng(), 2048)
        .and_then(|key| key.to_pkcs8_der().map_err(Into::into))
        .expect("a new RSA key")
        .as_bytes()
        .to_vec()
}

/// PayPal Orders v2, Payments v2, Disputes v1 and the certificate store.
pub type FakePayPal = Server<PayPal>;

pub struct PayPal {
    base_url: String,
    orders: BTreeMap<String, Value>,
    disputes: BTreeMap<String, Value>,
    valid_token: String,
    logins: u32,
    /// Status that the next captures get.
    capture_status: String,
    refunds: u32,
    events: u32,
}

impl Behaviour for PayPal {
    const IDEMPOTENCY_HEADER: &'static str = "paypal-request-id";

    fn raw(&mut self, request: &Received) -> Option<Vec<u8>> {
        (request.path == "/v1/notifications/certs/CERT-fake-1")
            .then(|| signing().certificate.clone())
    }

    fn handle(&mut self, request: &Received) -> Reply {
        let segments = request.segments();
        if segments == ["v1", "oauth2", "token"] {
            let login = BASE64.encode("fake_client:fake_client_secret");
            if request.header("authorization") != format!("Basic {login}") {
                return (401, json!({ "error": "invalid_client" }));
            }
            self.logins += 1;
            self.valid_token = format!("{TOKEN}_{}", self.logins);
            return (
                200,
                json!({ "access_token": self.valid_token, "token_type": "Bearer", "expires_in": 31668 }),
            );
        }
        if request.header("authorization") != format!("Bearer {}", self.valid_token) {
            return (401, json!({ "name": "AUTHENTICATION_FAILURE" }));
        }
        let missing = (404, json!({ "name": "RESOURCE_NOT_FOUND" }));
        match (request.method.as_str(), segments.as_slice()) {
            ("POST", ["v2", "checkout", "orders"]) => self.create(request),
            ("GET", ["v2", "checkout", "orders", id]) => match self.orders.get(*id) {
                Some(order) => (200, order.clone()),
                None => missing,
            },
            ("POST", ["v2", "checkout", "orders", id, "capture"]) => self.capture(id),
            ("GET", ["v2", "payments", "captures", id]) => match self.capture_of(id) {
                Some((order, capture)) => {
                    let mut capture = capture.clone();
                    capture["supplementary_data"] = json!({ "related_ids": { "order_id": order } });
                    (200, capture)
                }
                None => missing,
            },
            ("POST", ["v2", "payments", "captures", id, "refund"]) => self.refund(id, request),
            ("GET", ["v1", "customer", "disputes"]) => {
                let capture = request.query.get("disputed_transaction_id").cloned();
                let items: Vec<_> = self
                    .disputes
                    .values()
                    .filter(|dispute| {
                        dispute
                            .pointer("/disputed_transactions/0/seller_transaction_id")
                            .and_then(Value::as_str)
                            == capture.as_deref()
                    })
                    .map(|dispute| json!({ "dispute_id": dispute["dispute_id"] }))
                    .collect();
                (200, json!({ "items": items }))
            }
            ("GET", ["v1", "customer", "disputes", id]) => match self.disputes.get(*id) {
                Some(dispute) => (200, dispute.clone()),
                None => missing,
            },
            _ => missing,
        }
    }
}

impl PayPal {
    fn create(&mut self, request: &Received) -> Reply {
        let body = request.json();
        let context = body.pointer("/payment_source/paypal/experience_context/return_url");
        if body["intent"] != "CAPTURE" || context.is_none() {
            return (400, json!({ "name": "INVALID_REQUEST" }));
        }
        let id = format!("ORDER{}", self.orders.len() + 1);
        let order = json!({
            "id": id,
            "status": "PAYER_ACTION_REQUIRED",
            "purchase_units": body["purchase_units"],
            "payer": { "email_address": "buyer@example.com" },
            "links": [
                { "rel": "self", "href": format!("{}/v2/checkout/orders/{id}", self.base_url) },
                { "rel": "payer-action", "href": format!("{}/checkoutnow?token={id}", self.base_url) },
            ],
        });
        self.orders.insert(id, order.clone());
        (200, order)
    }

    fn capture(&mut self, id: &str) -> Reply {
        let refused = |issue: &str| {
            (
                422,
                json!({ "name": "UNPROCESSABLE_ENTITY", "details": [{ "issue": issue }] }),
            )
        };
        let Some(order) = self.orders.get_mut(id) else {
            return (404, json!({ "name": "RESOURCE_NOT_FOUND" }));
        };
        match order["status"].as_str() {
            Some("APPROVED") => {}
            Some("COMPLETED") => return refused("ORDER_ALREADY_CAPTURED"),
            _ => return refused("ORDER_NOT_APPROVED"),
        }
        order["status"] = "COMPLETED".into();
        order["purchase_units"][0]["payments"] = json!({ "captures": [{
            "id": format!("CAPTURE{}", id.trim_start_matches("ORDER")),
            "status": self.capture_status,
            "amount": order["purchase_units"][0]["amount"],
            "custom_id": order["purchase_units"][0]["custom_id"],
        }], "refunds": [] });
        (201, order.clone())
    }

    fn capture_of(&self, id: &str) -> Option<(&String, &Value)> {
        self.orders.iter().find_map(|(order_id, order)| {
            let capture = order.pointer("/purchase_units/0/payments/captures/0")?;
            (capture["id"] == id).then_some((order_id, capture))
        })
    }

    fn refund(&mut self, capture: &str, request: &Received) -> Reply {
        let Some(order_id) = self.capture_of(capture).map(|(order, _)| order.clone()) else {
            return (404, json!({ "name": "RESOURCE_NOT_FOUND" }));
        };
        self.refunds += 1;
        let body = request.json();
        let refund = json!({
            "id": format!("REFUND{}", self.refunds),
            "status": "COMPLETED",
            "amount": body["amount"],
            "custom_id": body["custom_id"],
            "links": [
                { "rel": "up", "href": format!("{}/v2/payments/captures/{capture}", self.base_url) },
            ],
        });
        if let Some(order) = self.orders.get_mut(&order_id) {
            let payments = &mut order["purchase_units"][0]["payments"];
            let paid = text(&payments["captures"][0], "/amount/value");
            let whole = paid == text(&body, "/amount/value");
            payments["captures"][0]["status"] = if whole {
                "REFUNDED"
            } else {
                "PARTIALLY_REFUNDED"
            }
            .into();
            if let Some(refunds) = payments["refunds"].as_array_mut() {
                refunds.push(refund.clone());
            }
        }
        (201, refund)
    }
}

impl Server<PayPal> {
    pub async fn run() -> Self {
        Self::start(|base_url| PayPal {
            base_url: base_url.to_owned(),
            orders: BTreeMap::new(),
            disputes: BTreeMap::new(),
            valid_token: String::new(),
            logins: 0,
            capture_status: "COMPLETED".into(),
            refunds: 0,
            events: 0,
        })
        .await
    }

    /// The settings that connect the adapter to this fake.
    pub fn settings(&self) -> Vec<(String, String)> {
        [
            ("PAYPAL_CLIENT_ID", "fake_client"),
            ("PAYPAL_CLIENT_SECRET", "fake_client_secret"),
            ("PAYPAL_WEBHOOK_IDS", "WEBHOOKNEW,WEBHOOKOLD"),
            ("PAYPAL_TEST_BASE_URL", self.base_url()),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
    }

    /// Changes one field of an order, such as its `status`.
    pub fn set_order(&self, order: &str, path: &str, value: Value) {
        if let Some(target) = self
            .lock()
            .behaviour
            .orders
            .get_mut(order)
            .and_then(|order| order.pointer_mut(path))
        {
            *target = value;
        }
    }

    /// Unapproved orders disappear after a while.
    pub fn forget_order(&self, order: &str) {
        self.lock().behaviour.orders.remove(order);
    }

    pub fn set_capture_status(&self, status: &str) {
        self.lock().behaviour.capture_status = status.into();
    }

    /// Makes the token in use invalid.
    pub fn withdraw_token(&self) {
        self.lock().behaviour.valid_token = "withdrawn".into();
    }

    /// Opens or updates the dispute of a capture.
    pub fn set_dispute(&self, capture: &str, amount: (&str, &str), status: &str, outcome: &str) {
        let id = format!("PP-D-{capture}");
        let mut dispute = json!({
            "dispute_id": id,
            "status": status,
            "dispute_amount": { "value": amount.0, "currency_code": amount.1 },
            "disputed_transactions": [{ "seller_transaction_id": capture }],
        });
        if !outcome.is_empty() {
            dispute["dispute_outcome"] = json!({ "outcome_code": outcome });
        }
        self.lock().behaviour.disputes.insert(id, dispute);
    }

    /// An event with this resource, signed for `webhook_id`.
    pub fn event(&self, kind: &str, resource: Value, webhook_id: &str, time: i64) -> SignedWebhook {
        self.signed(kind, resource, webhook_id, time, &signing().key)
    }

    /// The same, signed by a key that does not belong to the certificate.
    pub fn forged_event(
        &self,
        kind: &str,
        resource: Value,
        webhook_id: &str,
        time: i64,
    ) -> SignedWebhook {
        self.signed(kind, resource, webhook_id, time, &signing().other_key)
    }

    fn signed(
        &self,
        kind: &str,
        resource: Value,
        webhook_id: &str,
        time: i64,
        key: &[u8],
    ) -> SignedWebhook {
        let event = {
            let mut state = self.lock();
            state.behaviour.events += 1;
            state.behaviour.events
        };
        let body = json!({
            "id": format!("WH-{event}"),
            "event_type": kind,
            "resource": resource,
        })
        .to_string()
        .into_bytes();
        let transmission = format!("transmission-{event}");
        let time = DateTime::from_timestamp(time, 0)
            .unwrap_or_default()
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
        let message = format!(
            "{transmission}|{time}|{webhook_id}|{}",
            crc32fast::hash(&body)
        );
        let key = RsaKeyPair::from_pkcs8(key).expect("a valid test key");
        let mut signature = vec![0; key.public().modulus_len()];
        key.sign(
            &RSA_PKCS1_SHA256,
            &ring::rand::SystemRandom::new(),
            message.as_bytes(),
            &mut signature,
        )
        .expect("a signature");
        SignedWebhook {
            headers: vec![
                ("paypal-transmission-id".into(), transmission),
                ("paypal-transmission-time".into(), time),
                ("paypal-transmission-sig".into(), BASE64.encode(signature)),
                (
                    "paypal-cert-url".into(),
                    format!("{}/v1/notifications/certs/CERT-fake-1", self.base_url()),
                ),
                ("paypal-auth-algo".into(), "SHA256withRSA".into()),
            ],
            body,
        }
    }
}
