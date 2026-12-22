use std::collections::BTreeMap;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chrono::DateTime;
use serde_json::{json, Value};

use super::{text, Behaviour, Received, Reply, Server, SignedWebhook};

const API_KEY: &str = "fake_adyen_key";
const REPORT_KEY: &str = "fake_adyen_report_key";
const ACCOUNT: &str = "FakeMerchantECOM";

/// Adyen payment links and refunds as documented for Checkout API v72.
pub type FakeAdyen = Server<Adyen>;

pub struct Adyen {
    base_url: String,
    links: BTreeMap<String, Value>,
    refunds: u32,
    reports: BTreeMap<String, String>,
}

impl Behaviour for Adyen {
    const IDEMPOTENCY_HEADER: &'static str = "idempotency-key";

    fn raw(&mut self, request: &Received) -> Option<Vec<u8>> {
        match request.segments().as_slice() {
            ["v72", "reports", "download", "MerchantAccount", ACCOUNT, name]
                if request.header("x-api-key") == REPORT_KEY =>
            {
                self.reports
                    .get(*name)
                    .map(|report| report.clone().into_bytes())
            }
            _ => None,
        }
    }

    fn handle(&mut self, request: &Received) -> Reply {
        if request.header("x-api-key") == REPORT_KEY {
            return (404, error("905"));
        }
        if request.header("x-api-key") != API_KEY {
            return (401, error("000"));
        }
        let body = request.json();
        if request.method == "POST" && body["merchantAccount"] != ACCOUNT {
            return (403, error("901"));
        }
        match (request.method.as_str(), request.segments().as_slice()) {
            ("POST", ["v72", "paymentLinks"]) => {
                let id = format!("PL{}", self.links.len() + 1);
                let mut link = body;
                link["id"] = id.clone().into();
                link["status"] = "active".into();
                link["url"] = format!("{}/{id}", self.base_url).into();
                self.links.insert(id, link.clone());
                (201, link)
            }
            ("GET", ["v72", "paymentLinks", id]) => match self.links.get(*id) {
                Some(link) => (200, link.clone()),
                None => (404, error("905")),
            },
            ("PATCH", ["v72", "paymentLinks", id]) => match self.links.get_mut(*id) {
                Some(link) if link["status"] == "active" && body["status"] == "expired" => {
                    link["status"] = "expired".into();
                    (200, link.clone())
                }
                Some(_) => (422, error("906")),
                None => (404, error("905")),
            },
            ("POST", ["v72", "payments", payment, "refunds"]) => {
                self.refunds += 1;
                (
                    201,
                    json!({
                        "merchantAccount": ACCOUNT,
                        "paymentPspReference": payment,
                        "pspReference": format!("REFUND{:010}", self.refunds),
                        "reference": body["reference"],
                        "status": "received",
                        "amount": body["amount"],
                    }),
                )
            }
            _ => (404, error("905")),
        }
    }
}

fn error(code: &str) -> Value {
    json!({ "errorCode": code, "message": "for buyer@example.com" })
}

impl Server<Adyen> {
    pub const CURRENT_KEY: &'static str =
        "1111111111111111111111111111111111111111111111111111111111111111";
    pub const PREVIOUS_KEY: &'static str =
        "2222222222222222222222222222222222222222222222222222222222222222";

    pub async fn run() -> Self {
        Self::start(|base_url| Adyen {
            base_url: base_url.to_owned(),
            links: BTreeMap::new(),
            refunds: 0,
            reports: BTreeMap::new(),
        })
        .await
    }

    /// The settings that connect the adapter to this fake.
    pub fn settings(&self) -> Vec<(String, String)> {
        [
            ("ADYEN_API_KEY", API_KEY.to_owned()),
            ("ADYEN_REPORT_API_KEY", REPORT_KEY.to_owned()),
            ("ADYEN_MERCHANT_ACCOUNT", ACCOUNT.to_owned()),
            (
                "ADYEN_HMAC_KEYS",
                format!("{},{}", Self::CURRENT_KEY, Self::PREVIOUS_KEY),
            ),
            ("ADYEN_WEBHOOK_USERNAME", "adyen".to_owned()),
            ("ADYEN_WEBHOOK_PASSWORD", "fake-password".to_owned()),
            ("ADYEN_TEST_BASE_URL", format!("{}/v72", self.base_url())),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
    }

    pub fn set_link_status(&self, link: &str, status: &str) {
        if let Some(link) = self.lock().behaviour.links.get_mut(link) {
            link["status"] = status.into();
        }
    }

    /// Puts a payment accounting report up for download. A line is record type,
    /// payment, modification, order, modification's reference and amount.
    pub fn publish_report(&self, name: &str, lines: &[(&str, &str, &str, &str, &str, &str)]) {
        let report = Self::report(lines);
        self.lock()
            .behaviour
            .reports
            .insert(name.to_owned(), report);
    }

    pub fn report(lines: &[(&str, &str, &str, &str, &str, &str)]) -> String {
        let mut report = String::from(
            "Company Account,Merchant Account,Psp Reference,Merchant Reference,Payment Method,\
             Booking Date,TimeZone,Main Currency,Main Amount,Record Type,\
             Modification Merchant Reference,Modification Psp Reference\n",
        );
        for (kind, payment, modification, order, reference, amount) in lines {
            let (amount, currency) = amount.split_once(' ').expect("an amount like 9.99 EUR");
            report.push_str(&format!(
                "Fake,{ACCOUNT},{payment},{order},visa,2026-12-21 10:00:00,CET,{currency},\
                 {amount},{kind},{reference},{modification}\n"
            ));
        }
        report
    }

    /// One notification item. `reference` is the payment's own for payments
    /// and disputes, and the refund's for refunds.
    pub fn item(
        code: &str,
        success: bool,
        psp_reference: &str,
        original_reference: &str,
        reference: &str,
        amount: (i64, &str),
        time: i64,
    ) -> Value {
        let mut item = json!({
            "additionalData": {},
            "amount": { "value": amount.0, "currency": amount.1 },
            "pspReference": psp_reference,
            "eventCode": code,
            "eventDate": DateTime::from_timestamp(time, 0).unwrap_or_default().to_rfc3339(),
            "merchantAccountCode": ACCOUNT,
            "merchantReference": reference,
            "paymentMethod": "visa",
            "reason": "033899:1111:03/2030",
            "success": success.to_string(),
        });
        if !original_reference.is_empty() {
            item["originalReference"] = original_reference.into();
        }
        item
    }

    /// Signs the items and puts them in one webhook.
    pub fn webhook(items: Vec<Value>, key: &str) -> SignedWebhook {
        let items: Vec<Value> = items
            .into_iter()
            .map(|mut item| {
                crate::adyen::sign_item(&mut item, key);
                json!({ "NotificationRequestItem": item })
            })
            .collect();
        let login = BASE64.encode("adyen:fake-password");
        SignedWebhook {
            headers: vec![("authorization".into(), format!("Basic {login}"))],
            body: json!({ "live": "false", "notificationItems": items })
                .to_string()
                .into_bytes(),
        }
    }

    /// The reference that a refund request carried.
    pub fn last_refund_reference(&self) -> String {
        self.received()
            .iter()
            .rev()
            .find(|request| request.path.ends_with("/refunds"))
            .map(|request| text(&request.json(), "/reference"))
            .unwrap_or_default()
    }
}
