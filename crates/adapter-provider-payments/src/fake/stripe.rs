use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::{Behaviour, Received, Reply, Server, SignedWebhook};

const API_KEY: &str = "sk_test_fake_key";

/// Stripe Checkout as documented for API version 2026-12-16.endive.
pub type FakeStripe = Server<Stripe>;

pub struct Stripe {
    base_url: String,
    sessions: BTreeMap<String, Value>,
    intents: BTreeMap<String, Value>,
    refunds: Vec<Value>,
    disputes: Vec<Value>,
    events: u32,
}

impl Behaviour for Stripe {
    const IDEMPOTENCY_HEADER: &'static str = "idempotency-key";

    fn handle(&mut self, request: &Received) -> Reply {
        if request.header("authorization") != format!("Bearer {API_KEY}") {
            return (401, error("invalid_api_key"));
        }
        if request.header("stripe-version") != "2026-12-16.endive" {
            return (400, error("wrong_version"));
        }
        if request.method == "POST" && request.header("idempotency-key").is_empty() {
            return (400, error("no_idempotency_key"));
        }
        let by_payment = |items: &[Value]| {
            let payment = request.query.get("payment_intent").cloned();
            let data: Vec<_> = items
                .iter()
                .filter(|item| item["payment_intent"].as_str() == payment.as_deref())
                .cloned()
                .collect();
            (
                200,
                json!({ "object": "list", "has_more": false, "data": data }),
            )
        };
        match (request.method.as_str(), request.segments().as_slice()) {
            ("POST", ["v1", "checkout", "sessions"]) => self.create(request),
            ("GET", ["v1", "checkout", "sessions"]) => {
                by_payment(&self.sessions.values().cloned().collect::<Vec<_>>())
            }
            ("GET", ["v1", "checkout", "sessions", id]) => found(self.sessions.get(*id)),
            ("POST", ["v1", "checkout", "sessions", id, "expire"]) => {
                match self.sessions.get_mut(*id) {
                    Some(session) if session["status"] == "open" => {
                        session["status"] = "expired".into();
                        (200, session.clone())
                    }
                    Some(_) => (400, error("session_not_open")),
                    None => found(None),
                }
            }
            ("GET", ["v1", "payment_intents", id]) => found(self.intents.get(*id)),
            ("POST", ["v1", "refunds"]) => self.refund(request),
            ("GET", ["v1", "refunds"]) => by_payment(&self.refunds),
            ("GET", ["v1", "disputes"]) => by_payment(&self.disputes),
            _ => found(None),
        }
    }
}

impl Stripe {
    fn create(&mut self, request: &Received) -> Reply {
        let form = request.form();
        let field = |name: &str| form.get(name).cloned().unwrap_or_default();
        let amount = field("line_items[0][price_data][unit_amount]").parse::<i64>();
        if field("mode") != "payment" || field("success_url").is_empty() || amount.is_err() {
            return (400, error("parameter_missing"));
        }
        let id = format!("cs_test_{}", self.sessions.len() + 1);
        let session = json!({
            "id": id,
            "object": "checkout.session",
            "amount_total": amount.unwrap_or_default(),
            "currency": field("line_items[0][price_data][currency]"),
            "client_reference_id": field("client_reference_id"),
            "metadata": { "order_reference": field("metadata[order_reference]") },
            "livemode": false,
            "payment_intent": null,
            "payment_status": "unpaid",
            "status": "open",
            "url": format!("{}/pay/{id}", self.base_url),
            // Personal details that a real session carries too.
            "customer_details": { "email": "buyer@example.com" },
        });
        self.sessions.insert(id, session.clone());
        (200, session)
    }

    fn refund(&mut self, request: &Received) -> Reply {
        let form = request.form();
        let payment = form.get("payment_intent").cloned().unwrap_or_default();
        let amount: i64 = form
            .get("amount")
            .and_then(|value| value.parse().ok())
            .unwrap_or_default();
        let Some(session) = self
            .sessions
            .values()
            .find(|session| session["payment_intent"] == payment.as_str())
        else {
            return (400, error("resource_missing"));
        };
        let refunded: i64 = self
            .refunds
            .iter()
            .filter(|refund| refund["payment_intent"] == payment.as_str())
            .filter_map(|refund| refund["amount"].as_i64())
            .sum();
        if refunded + amount > session["amount_total"].as_i64().unwrap_or_default() {
            return (400, error("charge_already_refunded"));
        }
        let refund = json!({
            "id": format!("re_{}", self.refunds.len() + 1),
            "object": "refund",
            "amount": amount,
            "currency": session["currency"],
            "payment_intent": payment,
            "status": "pending",
            "metadata": {
                "refund_reference": form.get("metadata[refund_reference]"),
            },
        });
        self.refunds.push(refund.clone());
        (200, refund)
    }
}

fn error(code: &str) -> Value {
    json!({ "error": { "code": code, "type": "invalid_request_error", "message": "for buyer@example.com" } })
}

fn found(item: Option<&Value>) -> Reply {
    match item {
        Some(item) => (200, item.clone()),
        None => (404, error("resource_missing")),
    }
}

impl Server<Stripe> {
    pub async fn run() -> Self {
        Self::start(|base_url| Stripe {
            base_url: base_url.to_owned(),
            sessions: BTreeMap::new(),
            intents: BTreeMap::new(),
            refunds: Vec::new(),
            disputes: Vec::new(),
            events: 0,
        })
        .await
    }

    /// The settings that connect the adapter to this fake.
    pub fn settings(&self) -> Vec<(String, String)> {
        vec![
            ("STRIPE_SECRET_KEY".into(), API_KEY.into()),
            (
                "STRIPE_WEBHOOK_SECRETS".into(),
                "whsec_current,whsec_previous".into(),
            ),
            ("STRIPE_TEST_BASE_URL".into(), self.base_url().into()),
        ]
    }

    /// The buyer finishes. `payment_status` is `paid`, or `unpaid` for a slow
    /// method, and `intent_status` the state of the payment behind it.
    pub fn finish(&self, session: &str, payment_status: &str, intent_status: &str) {
        let mut state = self.lock();
        let payment = format!("pi_{}", session.trim_start_matches("cs_test_"));
        if let Some(session) = state.behaviour.sessions.get_mut(session) {
            session["status"] = "complete".into();
            session["payment_status"] = payment_status.into();
            session["payment_intent"] = payment.clone().into();
        }
        let intent = json!({ "id": payment, "status": intent_status });
        state.behaviour.intents.insert(payment, intent);
    }

    /// Changes one field of a session.
    pub fn set_session(&self, session: &str, field: &str, value: Value) {
        if let Some(session) = self.lock().behaviour.sessions.get_mut(session) {
            session[field] = value;
        }
    }

    pub fn set_refund_status(&self, refund: &str, status: &str) {
        for item in &mut self.lock().behaviour.refunds {
            if item["id"] == refund {
                item["status"] = status.into();
            }
        }
    }

    /// Opens or updates the dispute of a payment.
    pub fn set_dispute(&self, payment: &str, amount: i64, status: &str) {
        let mut state = self.lock();
        let currency = state
            .behaviour
            .sessions
            .values()
            .find(|session| session["payment_intent"] == payment)
            .map_or(Value::Null, |session| session["currency"].clone());
        state
            .behaviour
            .disputes
            .retain(|dispute| dispute["payment_intent"] != payment);
        state.behaviour.disputes.push(json!({
            "id": format!("dp_{payment}"),
            "object": "dispute",
            "amount": amount,
            "currency": currency,
            "payment_intent": payment,
            "status": status,
        }));
    }

    /// An event about a session, signed at `time` with `secret`.
    pub fn session_event(
        &self,
        kind: &str,
        session: &str,
        secret: &str,
        time: i64,
    ) -> SignedWebhook {
        let object = self.lock().behaviour.sessions.get(session).cloned();
        self.event(kind, object.unwrap_or_default(), secret, time)
    }

    /// An event about a refund or dispute, which names only the payment.
    pub fn payment_event(
        &self,
        kind: &str,
        payment: &str,
        secret: &str,
        time: i64,
    ) -> SignedWebhook {
        let object = json!({ "id": "obj_1", "payment_intent": payment });
        self.event(kind, object, secret, time)
    }

    fn event(&self, kind: &str, object: Value, secret: &str, time: i64) -> SignedWebhook {
        let mut state = self.lock();
        state.behaviour.events += 1;
        let body = json!({
            "id": format!("evt_{}", state.behaviour.events),
            "object": "event",
            "api_version": "2026-12-16.endive",
            "created": time,
            "livemode": false,
            "type": kind,
            "data": { "object": object },
        })
        .to_string()
        .into_bytes();
        let signature = crate::stripe::sign(secret, time, &body);
        SignedWebhook {
            headers: vec![(
                "stripe-signature".into(),
                format!("t={time},v1={signature},v0=ignored"),
            )],
            body,
        }
    }
}
