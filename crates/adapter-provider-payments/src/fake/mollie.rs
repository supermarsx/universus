use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::{Behaviour, Received, Reply, Server, SignedWebhook};

const API_KEY: &str = "test_fake_key";

/// Mollie's Payments API v2 as documented.
pub type FakeMollie = Server<Mollie>;

pub struct Mollie {
    base_url: String,
    payments: BTreeMap<String, Value>,
}

impl Behaviour for Mollie {
    const IDEMPOTENCY_HEADER: &'static str = "idempotency-key";

    fn handle(&mut self, request: &Received) -> Reply {
        if request.header("authorization") != format!("Bearer {API_KEY}") {
            return (401, json!({ "status": 401, "title": "Unauthorized" }));
        }
        let missing = (404, json!({ "status": 404, "title": "Not Found" }));
        match (request.method.as_str(), request.segments().as_slice()) {
            ("POST", ["v2", "payments"]) => {
                let body = request.json();
                let id = format!("tr_{}", self.payments.len() + 1);
                let payment = json!({
                    "resource": "payment",
                    "id": id,
                    "mode": "test",
                    "status": "open",
                    "isCancelable": true,
                    "amount": body["amount"],
                    "metadata": body["metadata"],
                    "description": body["description"],
                    "_embedded": { "refunds": [], "chargebacks": [] },
                    "_links": { "checkout": {
                        "href": format!("{}/checkout/{id}", self.base_url),
                        "type": "text/html",
                    }},
                });
                self.payments.insert(id, payment.clone());
                (201, payment)
            }
            ("GET", ["v2", "payments", id]) => match self.payments.get(*id) {
                Some(payment) => {
                    let mut payment = payment.clone();
                    if request.query.get("embed").map(String::as_str) != Some("refunds,chargebacks")
                    {
                        payment["_embedded"] = Value::Null;
                    }
                    (200, payment)
                }
                None => missing,
            },
            ("DELETE", ["v2", "payments", id]) => match self.payments.get_mut(*id) {
                Some(payment) if payment["status"] == "open" => {
                    payment["status"] = "canceled".into();
                    (200, payment.clone())
                }
                Some(_) => (422, json!({ "status": 422, "field": "id" })),
                None => missing,
            },
            ("POST", ["v2", "payments", id, "refunds"]) => match self.payments.get_mut(*id) {
                Some(payment) if payment["status"] == "paid" => {
                    let body = request.json();
                    let refunds = payment["_embedded"]["refunds"].as_array_mut();
                    let refund = json!({
                        "resource": "refund",
                        "id": format!("re_{}", refunds.as_ref().map_or(0, |list| list.len()) + 1),
                        "status": "pending",
                        "amount": body["amount"],
                        "metadata": body["metadata"],
                        "paymentId": id,
                    });
                    if let Some(refunds) = refunds {
                        refunds.push(refund.clone());
                    }
                    (201, refund)
                }
                Some(_) => (422, json!({ "status": 422, "field": "amount" })),
                None => missing,
            },
            _ => missing,
        }
    }
}

impl Server<Mollie> {
    pub async fn run() -> Self {
        Self::start(|base_url| Mollie {
            base_url: base_url.to_owned(),
            payments: BTreeMap::new(),
        })
        .await
    }

    /// The settings that connect the adapter to this fake.
    pub fn settings(&self) -> Vec<(String, String)> {
        vec![
            ("MOLLIE_API_KEY".into(), API_KEY.into()),
            ("MOLLIE_TEST_BASE_URL".into(), self.base_url().into()),
        ]
    }

    /// Changes one field of a payment, such as its `status`.
    pub fn set_payment(&self, payment: &str, field: &str, value: Value) {
        if let Some(payment) = self.lock().behaviour.payments.get_mut(payment) {
            payment[field] = value;
        }
    }

    pub fn set_refund_status(&self, payment: &str, refund: &str, status: &str) {
        if let Some(payment) = self.lock().behaviour.payments.get_mut(payment) {
            for item in payment["_embedded"]["refunds"]
                .as_array_mut()
                .into_iter()
                .flatten()
            {
                if item["id"] == refund {
                    item["status"] = status.into();
                }
            }
        }
    }

    pub fn set_chargeback(&self, payment: &str, reversed_at: Option<&str>) {
        if let Some(payment) = self.lock().behaviour.payments.get_mut(payment) {
            payment["_embedded"]["chargebacks"] = json!([{
                "resource": "chargeback",
                "id": "chb_1",
                "amount": payment["amount"],
                "reversedAt": reversed_at,
            }]);
        }
    }

    /// Mollie's webhook: a form with the id, and no signature.
    pub fn webhook(&self, payment: &str) -> SignedWebhook {
        SignedWebhook {
            headers: vec![(
                "content-type".into(),
                "application/x-www-form-urlencoded".into(),
            )],
            body: format!("id={payment}").into_bytes(),
        }
    }
}
