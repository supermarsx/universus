//! Adyen Pay by Link, Adyen's hosted payment page.
//!
//! Source: docs.adyen.com, Checkout API v72, read 2026-12-22. Payment links
//! were chosen over `/sessions` with `mode: hosted` because their state can be
//! read and closed from the server; a hosted session's result needs a value
//! that travels through the browser.
//!
//! Adyen has no call to read a payment, a refund or a dispute. The signed
//! webhooks are the only source for them. The signature covers eight fields,
//! and nothing outside those eight is trusted here. The time is not among them.

use std::time::SystemTime;

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chrono::DateTime;
use hmac::{Hmac, Mac};
use reqwest::header::HeaderValue;
use reqwest::Method;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::adyen_report::{is_report_name, updates};
use crate::gateway::{
    check_record, checkout_of, idempotency_key, now_millis, refund_update, seconds, update, Subject,
};
use crate::http::{id, secret_header, Call, Endpoint, Http};
use crate::json::Answer;
use crate::record::{Basis, Charge, ChargeState, CheckoutState, Facts, Lookup};
use crate::{
    Checkout, CheckoutRequest, Dispute, DisputeState, Mode, Money, Notice, OrderReference,
    PaymentError, PaymentGateway, PaymentRecord, Provider, Refund, RefundRequest, RefundState,
    Secret, Update, WebhookError, WebhookRequest,
};

const P: Provider = Provider::Adyen;
/// Adyen repeats a delivery for up to 30 days. `eventDate` is not signed, so
/// this only sorts out old notices; replays are caught by the event key.
const LONGEST_AGE_SECONDS: i64 = 31 * 24 * 3600;
const LONGEST_LEAD_SECONDS: i64 = 300;

#[derive(Debug)]
pub struct AdyenGateway {
    http: Http,
    api_key: HeaderValue,
    merchant_account: String,
    /// One decoded key, or two while a new key spreads at Adyen.
    hmac_keys: Vec<HmacKey>,
    /// `user:password` of the webhook, if basic authentication is switched on.
    webhook_login: Option<Secret>,
    /// The report server and the key of the report user.
    reports: Option<(Http, HeaderValue)>,
    mode: Mode,
}

pub(crate) struct AdyenConfig<'a> {
    pub mode: Mode,
    pub live_prefix: Option<&'a str>,
    pub api_key: &'a Secret,
    pub merchant_account: String,
    pub hmac_keys: Vec<Secret>,
    pub webhook_login: Option<Secret>,
    pub report_api_key: Option<Secret>,
    pub test_endpoint: Option<Endpoint>,
}

struct HmacKey(zeroize::Zeroizing<Vec<u8>>);

impl std::fmt::Debug for HmacKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl AdyenGateway {
    pub(crate) fn new(config: AdyenConfig<'_>) -> Result<Self, &'static str> {
        let report_endpoint = match (&config.test_endpoint, config.mode) {
            (Some(endpoint), _) => endpoint.clone(),
            (None, Mode::Test) => Endpoint::official("https://ca-test.adyen.com")?,
            (None, Mode::Live) => Endpoint::official("https://ca-live.adyen.com")?,
        };
        let reports = config
            .report_api_key
            .map(|key| {
                Ok::<_, &'static str>((
                    Http::for_reports(P, report_endpoint)?,
                    secret_header("", &key)?,
                ))
            })
            .transpose()?;
        let endpoint = match (config.test_endpoint, config.mode) {
            (Some(_), Mode::Live) => return Err("live keys never go to a test address"),
            (Some(endpoint), Mode::Test) => endpoint,
            (None, Mode::Test) => Endpoint::official("https://checkout-test.adyen.com/v72")?,
            (None, Mode::Live) => {
                let prefix = config
                    .live_prefix
                    .ok_or("live mode needs the Adyen live URL prefix")?;
                let valid = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
                if prefix.is_empty() || prefix.len() > 63 || !prefix.bytes().all(valid) {
                    return Err("the Adyen live URL prefix has only letters, digits and -");
                }
                Endpoint::official(&format!(
                    "https://{prefix}-checkout-live.adyenpayments.com/checkout/v72"
                ))?
            }
        };
        let hmac_keys = config
            .hmac_keys
            .iter()
            .map(|key| {
                hex::decode(key.expose())
                    .ok()
                    .filter(|key| key.len() >= 32)
                    .map(|key| HmacKey(key.into()))
                    .ok_or("an Adyen HMAC key is 64 hexadecimal digits")
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            http: Http::new(P, endpoint)?,
            api_key: secret_header("", config.api_key)?,
            merchant_account: config.merchant_account,
            hmac_keys,
            webhook_login: config.webhook_login,
            reports,
            mode: config.mode,
        })
    }

    fn call(&self, mut call: Call) -> Call {
        call.headers.insert("x-api-key", self.api_key.clone());
        call
    }

    fn check_login(&self, request: WebhookRequest<'_>) -> Result<(), WebhookError> {
        let Some(login) = &self.webhook_login else {
            return Ok(());
        };
        let sent = request
            .header("authorization")?
            .and_then(|value| value.strip_prefix("Basic "))
            .ok_or(WebhookError::NotAuthentic)?;
        // Hashing both sides hides the length of the real one.
        let expected = Sha256::digest(BASE64.encode(login.expose()));
        if bool::from(Sha256::digest(sent).ct_eq(&expected)) {
            Ok(())
        } else {
            Err(WebhookError::NotAuthentic)
        }
    }

    fn check_item(&self, item: &Item<'_>) -> Result<(), WebhookError> {
        let signature = BASE64
            .decode(item.signature)
            .map_err(|_| WebhookError::Malformed("the signature"))?;
        let text = item.signed_text()?;
        let valid = self.hmac_keys.iter().any(|key| {
            Hmac::<Sha256>::new_from_slice(&key.0).is_ok_and(|mut mac| {
                mac.update(text.as_bytes());
                // Compares in constant time.
                mac.verify_slice(&signature).is_ok()
            })
        });
        if valid && item.merchant_account == self.merchant_account {
            Ok(())
        } else {
            Err(WebhookError::NotAuthentic)
        }
    }

    fn link_update(
        &self,
        link: &Value,
        observed: i64,
        expected_id: &str,
    ) -> Result<Update, PaymentError> {
        let link = Answer::new(P, link);
        if link.id("/id")? != expected_id
            || link.find("/merchantAccount") != Some(&self.merchant_account)
        {
            return Err(link.unexpected("another payment link than the one asked for"));
        }
        let mut facts = Facts::default();
        facts.checkout = Some(match link.find("/status") {
            Some("active") => CheckoutState::Open,
            Some("paymentPending") => CheckoutState::Processing,
            Some("expired") => CheckoutState::Expired,
            Some("completed" | "paid") => {
                facts.completed_amount =
                    Some(link.integer_money("/amount/value", "/amount/currency")?);
                CheckoutState::Completed
            }
            other => {
                facts.flag("link", other.unwrap_or("missing"));
                CheckoutState::Open
            }
        });
        let lookup = Lookup {
            order: link.find("/reference").and_then(|value| value.parse().ok()),
            checkout_id: Some(expected_id.to_owned()),
            payment_id: None,
        };
        Ok(update(
            P,
            self.mode,
            lookup,
            Basis::Snapshot(observed),
            facts,
        ))
    }

    async fn read_link(&self, link_id: &str) -> Result<Update, PaymentError> {
        let observed = now_millis();
        let path = format!("/paymentLinks/{}", id(link_id)?);
        let link = self.http.send(&self.call(Call::get(path))).await?;
        self.link_update(&link, observed, link_id)
    }
}

/// The eight signed fields of a notification, and the signature.
struct Item<'a> {
    psp_reference: &'a str,
    original_reference: &'a str,
    merchant_account: &'a str,
    merchant_reference: &'a str,
    value: i64,
    currency: &'a str,
    event_code: &'a str,
    success: &'a str,
    signature: &'a str,
}

impl<'a> Item<'a> {
    fn read(json: &'a Value) -> Result<Self, WebhookError> {
        let optional = |path: &str| match json.pointer(path) {
            None | Some(Value::Null) => Ok(""),
            Some(Value::String(text)) => Ok(text.as_str()),
            Some(_) => Err(WebhookError::Malformed("a field has the wrong type")),
        };
        let required = |path: &str| match optional(path)? {
            "" => Err(WebhookError::Malformed("a signed field is missing")),
            text => Ok(text),
        };
        Ok(Self {
            psp_reference: required("/pspReference")?,
            original_reference: optional("/originalReference")?,
            merchant_account: required("/merchantAccountCode")?,
            merchant_reference: optional("/merchantReference")?,
            value: json
                .pointer("/amount/value")
                .and_then(Value::as_i64)
                .ok_or(WebhookError::Malformed("a signed field is missing"))?,
            currency: required("/amount/currency")?,
            event_code: required("/eventCode")?,
            success: match json.pointer("/success") {
                Some(Value::Bool(true)) => "true",
                Some(Value::Bool(false)) => "false",
                _ => required("/success")?,
            },
            signature: required("/additionalData/hmacSignature")?,
        })
    }

    fn signed_text(&self) -> Result<String, WebhookError> {
        let value = self.value.to_string();
        let fields = [
            self.psp_reference,
            self.original_reference,
            self.merchant_account,
            self.merchant_reference,
            &value,
            self.currency,
            self.event_code,
            self.success,
        ];
        // Adyen joins the fields with colons and escapes nothing. A colon in a
        // field would let the same signature fit other fields.
        if fields.iter().any(|field| field.contains(':')) {
            return Err(WebhookError::Malformed("a signed field contains a colon"));
        }
        Ok(fields.join(":"))
    }

    /// `ORDER` for the payment, `ORDER.REFUND` for a refund made through us.
    fn references(&self) -> (Option<OrderReference>, Option<crate::RefundReference>) {
        match self.merchant_reference.split_once('.') {
            Some((order, refund)) => (order.parse().ok(), refund.parse().ok()),
            None => (self.merchant_reference.parse().ok(), None),
        }
    }

    fn notice(&self, mode: Mode) -> Result<Option<Notice>, WebhookError> {
        let success = match self.success {
            "true" => true,
            "false" => false,
            _ => return Err(WebhookError::Malformed("the success field")),
        };
        let amount = || {
            Money::from_wire_integer(P, self.value, self.currency)
                .map_err(|_| WebhookError::Malformed("the amount"))
        };
        // Adyen puts the file name where payments have their id. The address
        // in the notice is not signed, so it is not used.
        if self.event_code == "REPORT_AVAILABLE" {
            return Ok(
                (success && is_report_name(self.psp_reference)).then(|| Notice {
                    provider: P,
                    mode,
                    event_key: Some(format!("REPORT_AVAILABLE:{}:true", self.psp_reference)),
                    lookup: Lookup::default(),
                    subject: Subject::Report(self.psp_reference.to_owned()),
                    flags: Facts::default(),
                }),
            );
        }
        let (order, refund_reference) = self.references();
        let mut facts = Facts::default();
        let payment = if self.original_reference.is_empty() {
            self.psp_reference
        } else {
            self.original_reference
        };
        let mut payment_id = Some(payment.to_owned());
        let own = self.psp_reference.to_owned();

        use DisputeState::{Closed, Inquiry, Lost, Open, Won};
        // The stage follows Adyen's dispute flow, so late notices do no harm.
        let dispute = match self.event_code {
            "NOTIFICATION_OF_FRAUD" => Some((Closed, 0)),
            "REQUEST_FOR_INFORMATION" => Some((Inquiry, 0)),
            "NOTIFICATION_OF_CHARGEBACK" => Some((Open, 1)),
            "CHARGEBACK" => Some((Open, 2)),
            "DISPUTE_DEFENSE_PERIOD_ENDED" => Some((Lost, 3)),
            "CHARGEBACK_REVERSED" => Some((Won, 4)),
            "ISSUER_RESPONSE_TIMEFRAME_EXPIRED" => Some((Won, 5)),
            "SECOND_CHARGEBACK" => Some((Lost, 6)),
            "PREARBITRATION_OPEN" => Some((Open, 7)),
            "PREARBITRATION_DECLINED" => Some((Open, 8)),
            "PREARBITRATION_ACCEPTED" | "PREARBITRATION_LOST" => Some((Lost, 9)),
            "PREARBITRATION_WON" | "PREARBITRATION_ISSUER_WITHDRAWN" => Some((Won, 9)),
            "SCHEME_ARBITRATION" => Some((Open, 10)),
            "SCHEME_ARBITRATION_LOST" => Some((Lost, 11)),
            "SCHEME_ARBITRATION_WON" => Some((Won, 11)),
            _ => None,
        };
        if let Some((state, stage)) = dispute {
            if self.original_reference.is_empty() {
                // The dashboard setting that adds the payment is missing.
                facts.flag("dispute_without_payment", self.event_code);
                payment_id = None;
            }
            facts.disputes.insert(
                own,
                Dispute {
                    amount: amount()?,
                    state,
                    stage,
                },
            );
        } else {
            match (self.event_code, success) {
                ("AUTHORISATION", true) => {
                    facts.charges.insert(
                        own,
                        Charge {
                            amount: amount()?,
                            state: ChargeState::Confirmed,
                        },
                    );
                    facts.checkout = Some(CheckoutState::Completed);
                }
                ("AUTHORISATION", false) => {
                    facts.attempt_failed = Some(true);
                    payment_id = None;
                }
                // Money that was confirmed will not arrive after all.
                ("CAPTURE_FAILED" | "CANCELLATION" | "TECHNICAL_CANCEL" | "EXPIRE", true) => {
                    facts.charges.insert(
                        payment.to_owned(),
                        Charge {
                            amount: amount()?,
                            state: ChargeState::Voided,
                        },
                    );
                }
                ("REFUND" | "REFUND_FAILED" | "REFUNDED_REVERSED", _) => {
                    let state = if self.event_code == "REFUND" && success {
                        RefundState::Succeeded
                    } else {
                        RefundState::Failed
                    };
                    facts.refunds.insert(
                        own,
                        Refund {
                            amount: amount()?,
                            state,
                            reference: refund_reference,
                        },
                    );
                }
                ("CAPTURE", _) | ("CANCELLATION" | "TECHNICAL_CANCEL", false) => return Ok(None),
                // Reports, terminal events and the like name no order of ours.
                _ if order.is_none() => return Ok(None),
                ("INFORMATION_SUPPLIED" | "ISSUER_COMMENTS" | "OFFER_CLOSED", _) => {
                    return Ok(None)
                }
                _ => facts.flag("event", self.event_code),
            }
        }
        Ok(Some(Notice {
            provider: P,
            mode,
            // Adyen: duplicates share the event code and the PSP reference.
            event_key: Some(format!(
                "{}:{}:{}",
                self.event_code, self.psp_reference, self.success
            )),
            lookup: Lookup {
                order,
                checkout_id: None,
                payment_id,
            },
            subject: Subject::Facts(Box::new(facts)),
            flags: Facts::default(),
        }))
    }
}

fn check_age(json: &Value, now: i64) -> Result<(), WebhookError> {
    let sent = json
        .get("eventDate")
        .and_then(Value::as_str)
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .ok_or(WebhookError::Malformed("the event date"))?
        .timestamp();
    if sent < now.saturating_sub(LONGEST_AGE_SECONDS)
        || sent > now.saturating_add(LONGEST_LEAD_SECONDS)
    {
        return Err(WebhookError::OutsideTolerance);
    }
    Ok(())
}

#[async_trait]
impl PaymentGateway for AdyenGateway {
    fn provider(&self) -> Provider {
        P
    }

    fn mode(&self) -> Mode {
        self.mode
    }

    async fn create_checkout(&self, request: &CheckoutRequest) -> Result<Checkout, PaymentError> {
        request.validate(self.http.endpoint.is_test_override)?;
        let order = request.order.as_str();
        let mut body = json!({
            "merchantAccount": self.merchant_account,
            "reference": order,
            "amount": {
                "currency": request.amount.currency().code(),
                "value": request.amount.to_wire_integer(P)?,
            },
            "description": request.description,
            "returnUrl": request.return_url.as_str(),
            "shopperLocale": request.locale.tag(),
            "reusable": false,
        });
        if let Some(time) = request.expires_at {
            let time = DateTime::from_timestamp(time, 0)
                .ok_or(PaymentError::InvalidRequest("the expiry time"))?;
            body["expiresAt"] = Value::String(time.to_rfc3339());
        }
        let call = self
            .call(Call::new(Method::POST, "/paymentLinks").json(&body))
            .header("idempotency-key", &idempotency_key(P, "create", &[order]));
        let link = self.http.send(&call).await?;
        let link = Answer::new(P, &link);
        if link.integer_money("/amount/value", "/amount/currency")? != request.amount
            || link.find("/reference") != Some(order)
        {
            return Err(link.unexpected("a checkout that is not the one we asked for"));
        }
        Ok(Checkout {
            checkout_id: link.id("/id")?.to_owned(),
            redirect_url: self.http.endpoint.page_url(
                P,
                link.text("/url", "a checkout without an address")?,
                &["adyen.link", "adyen.com"],
            )?,
        })
    }

    async fn verify_webhook(
        &self,
        request: WebhookRequest<'_>,
        now: SystemTime,
    ) -> Result<Vec<Notice>, WebhookError> {
        request.check_size()?;
        self.check_login(request)?;
        let body: Value = serde_json::from_slice(request.body)
            .map_err(|_| WebhookError::Malformed("the body is not JSON"))?;
        let items = body
            .get("notificationItems")
            .and_then(Value::as_array)
            .filter(|items| (1..=100).contains(&items.len()))
            .ok_or(WebhookError::Malformed("no notification items"))?;
        let live = match body.get("live") {
            Some(Value::String(text)) => text == "true",
            Some(Value::Bool(live)) => *live,
            _ => return Err(WebhookError::Malformed("the live field")),
        };

        // Every item must be good before any of them counts.
        let mut notices = Vec::new();
        for item in items {
            let json = item
                .get("NotificationRequestItem")
                .ok_or(WebhookError::Malformed("no notification item"))?;
            let item = Item::read(json)?;
            self.check_item(&item)?;
            check_age(json, seconds(now))?;
            notices.extend(item.notice(self.mode)?);
        }
        if live != (self.mode == Mode::Live) {
            return Err(WebhookError::WrongMode);
        }
        Ok(notices)
    }

    async fn resolve(&self, notice: &Notice) -> Result<Option<Update>, PaymentError> {
        let Subject::Facts(facts) = &notice.subject else {
            return Err(PaymentError::Unsupported);
        };
        let mut result = update(
            P,
            self.mode,
            notice.lookup.clone(),
            Basis::Event,
            (**facts).clone(),
        );
        result.event_key = notice.event_key.clone();
        if notice.provider != P || notice.mode != self.mode {
            return Err(PaymentError::InvalidRequest(
                "the notice belongs to another gateway or mode",
            ));
        }
        Ok(Some(result))
    }

    async fn refresh(&self, record: &PaymentRecord) -> Result<Update, PaymentError> {
        check_record(self, record)?;
        self.read_link(checkout_of(record)?).await
    }

    async fn cancel_checkout(&self, record: &PaymentRecord) -> Result<Update, PaymentError> {
        check_record(self, record)?;
        let link_id = id(checkout_of(record)?)?;
        let observed = now_millis();
        let call = self.call(
            Call::new(Method::PATCH, format!("/paymentLinks/{link_id}"))
                .json(&json!({ "status": "expired" })),
        );
        let mut result = match self.http.send(&call).await {
            Ok(link) => self.link_update(&link, observed, link_id)?,
            Err(PaymentError::Rejected { .. }) => self.read_link(link_id).await?,
            Err(error) => return Err(error),
        };
        if result.facts.checkout != Some(CheckoutState::Expired) {
            return Err(PaymentError::NotAllowedNow("the checkout is finished"));
        }
        result.facts.cancel_requested = true;
        Ok(result)
    }

    async fn refund(
        &self,
        record: &PaymentRecord,
        request: &RefundRequest,
    ) -> Result<Update, PaymentError> {
        check_record(self, record)?;
        let payment = id(record.check_refund(request.amount)?)?;
        let order = record.order().as_str();
        let reference = request.reference.as_str();
        let call = self
            .call(
                Call::new(Method::POST, format!("/payments/{payment}/refunds")).json(&json!({
                    "merchantAccount": self.merchant_account,
                    "amount": {
                        "currency": request.amount.currency().code(),
                        "value": request.amount.to_wire_integer(P)?,
                    },
                    // At most 77 of the 80 characters that Adyen allows.
                    "reference": format!("{order}.{reference}"),
                })),
            )
            .header(
                "idempotency-key",
                &idempotency_key(P, "refund", &[order, reference]),
            );
        let answer = self.http.send(&call).await?;
        let answer = Answer::new(P, &answer);
        if answer.find("/status") != Some("received")
            || answer.integer_money("/amount/value", "/amount/currency")? != request.amount
        {
            return Err(answer.unexpected("a refund that is not the one we asked for"));
        }
        let refund_id = answer.id("/pspReference")?.to_owned();
        Ok(refund_update(
            self,
            record,
            request,
            refund_id,
            RefundState::Pending,
        ))
    }

    async fn report(&self, name: &str) -> Result<Vec<Update>, PaymentError> {
        let Some((http, key)) = &self.reports else {
            return Err(PaymentError::NotAllowedNow(
                "ADYEN_REPORT_API_KEY is missing",
            ));
        };
        if !is_report_name(name) {
            return Err(PaymentError::InvalidRequest(
                "not a payment accounting report",
            ));
        }
        let mut call = Call::get(format!(
            "/reports/download/MerchantAccount/{}/{name}",
            id(&self.merchant_account)?
        ));
        call.headers.insert("x-api-key", key.clone());
        self.read_report(&http.send_raw(&call).await?)
    }

    fn read_report(&self, file: &[u8]) -> Result<Vec<Update>, PaymentError> {
        updates(file, &self.merchant_account, self.mode)
    }
}

/// Signs one notification item in place, for tests.
#[cfg(any(test, feature = "fakes"))]
pub(crate) fn sign_item(json: &mut Value, key_hex: &str) {
    json["additionalData"]["hmacSignature"] = "unsigned".into();
    let signature = {
        let item = Item::read(json).unwrap_or_else(|_| panic!("a complete item"));
        let key = hex::decode(key_hex).expect("a hexadecimal key");
        let mut mac = Hmac::<Sha256>::new_from_slice(&key).expect("any key length works");
        mac.update(
            item.signed_text()
                .unwrap_or_else(|_| panic!("no colons"))
                .as_bytes(),
        );
        BASE64.encode(mac.finalize().into_bytes())
    };
    json["additionalData"]["hmacSignature"] = signature.into();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The key, notification and signature printed in Adyen's documentation.
    const DOCUMENTED_KEY: &str = "44782DEF547AAA06C910C43932B1EB0C71FC68D9D0C057550C48EC2ACF6BA056";

    fn documented_item() -> Value {
        json!({
            "additionalData": { "hmacSignature": "coqCmt/IZ4E3CzPvMY8zTjQVL5hYJUiBRg8UU+iCWo0=" },
            "amount": { "value": 1130, "currency": "EUR" },
            "pspReference": "7914073381342284",
            "eventCode": "AUTHORISATION",
            "eventDate": "2019-05-06T17:15:34.121+02:00",
            "merchantAccountCode": "TestMerchant",
            "merchantReference": "TestPayment-1407325143704",
            "paymentMethod": "visa",
            "success": "true"
        })
    }

    fn gateway(keys: &[&str]) -> AdyenGateway {
        AdyenGateway::new(AdyenConfig {
            mode: Mode::Test,
            live_prefix: None,
            api_key: &Secret::new("key"),
            merchant_account: "TestMerchant".into(),
            hmac_keys: keys.iter().map(|key| Secret::new(*key)).collect(),
            webhook_login: None,
            report_api_key: None,
            test_endpoint: None,
        })
        .unwrap()
    }

    #[test]
    fn accepts_the_signature_from_adyens_documentation() {
        let json = documented_item();
        let item = Item::read(&json).unwrap();
        assert_eq!(gateway(&[DOCUMENTED_KEY]).check_item(&item), Ok(()));
        let other = "00".repeat(32);
        assert_eq!(gateway(&[&other, DOCUMENTED_KEY]).check_item(&item), Ok(()));
        assert_eq!(
            gateway(&[&other]).check_item(&item),
            Err(WebhookError::NotAuthentic)
        );
    }

    #[test]
    fn every_signed_field_is_protected() {
        for (path, value) in [
            ("/pspReference", json!("7914073381342285")),
            ("/merchantAccountCode", json!("Other")),
            ("/merchantReference", json!("TestPayment-2")),
            ("/amount/value", json!(1)),
            ("/amount/currency", json!("USD")),
            ("/eventCode", json!("REFUND")),
            ("/success", json!("false")),
        ] {
            let mut json = documented_item();
            *json.pointer_mut(path).unwrap() = value;
            let item = Item::read(&json).unwrap();
            assert_eq!(
                gateway(&[DOCUMENTED_KEY]).check_item(&item),
                Err(WebhookError::NotAuthentic),
                "{path}"
            );
        }
        let mut json = documented_item();
        json["originalReference"] = json!("X");
        assert!(gateway(&[DOCUMENTED_KEY])
            .check_item(&Item::read(&json).unwrap())
            .is_err());
    }

    #[test]
    fn fields_cannot_be_shifted_with_colons() {
        // Joined with colons, these fields read exactly like the original.
        let mut json = documented_item();
        json["pspReference"] = json!("7914073381342284:");
        json["merchantAccountCode"] = json!("TestMerchant");
        assert!(matches!(
            Item::read(&json).unwrap().signed_text(),
            Err(WebhookError::Malformed(_))
        ));
    }

    #[test]
    fn the_live_address_is_built_from_a_checked_prefix() {
        let live = |prefix: Option<&str>| {
            AdyenGateway::new(AdyenConfig {
                mode: Mode::Live,
                live_prefix: prefix,
                api_key: &Secret::new("key"),
                merchant_account: "M".into(),
                hmac_keys: vec![],
                webhook_login: None,
                report_api_key: None,
                test_endpoint: None,
            })
        };
        assert_eq!(
            live(Some("1797a841fbb37ca7-AdyenDemo"))
                .unwrap()
                .http
                .endpoint
                .base
                .as_str(),
            "https://1797a841fbb37ca7-adyendemo-checkout-live.adyenpayments.com/checkout/v72"
        );
        for bad in [
            None,
            Some(""),
            Some("evil.example/"),
            Some("a.b"),
            Some("x@y"),
        ] {
            assert!(live(bad).is_err());
        }
    }
}
