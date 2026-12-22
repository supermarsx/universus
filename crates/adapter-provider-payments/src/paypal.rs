//! PayPal Checkout, Orders v2 with redirect approval.
//!
//! Source: developer.paypal.com, Orders v2 (schema 2.36), Payments v2 (2.12),
//! Disputes v1 (1.14), Webhooks v1 (1.11), read 2026-12-22.
//!
//! The buyer approves at PayPal; the money moves only when we capture.
//! Webhooks are signed with PayPal's certificate, not with a shared secret.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime};

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chrono::DateTime;
use reqwest::header::{HeaderValue, AUTHORIZATION};
use reqwest::Method;
use serde_json::{json, Value};
use tokio::sync::Mutex;
use url::Url;

use crate::gateway::{
    check_record, checkout_of, idempotency_key, now_millis, refund_update, seconds, update, Subject,
};
use crate::http::{id, secret_header, Call, Endpoint, Http};
use crate::json::Answer;
use crate::record::{Basis, Charge, ChargeState, CheckoutState, Facts, Lookup};
use crate::{
    Checkout, CheckoutRequest, Dispute, DisputeState, Mode, Money, Notice, PaymentError,
    PaymentGateway, PaymentRecord, Provider, Refund, RefundRequest, RefundState, Secret, Update,
    WebhookError, WebhookRequest,
};

const P: Provider = Provider::PayPal;
/// PayPal repeats a delivery for up to three days and does not say whether the
/// signed time changes, so an older limit could lose real notices.
const LONGEST_AGE_SECONDS: i64 = 3 * 24 * 3600 + 3600;
const LONGEST_LEAD_SECONDS: i64 = 300;
const CERTIFICATE_PATH: &str = "/v1/notifications/certs/";
const CERTIFICATES_KEPT: usize = 8;

pub struct PayPalGateway {
    http: Http,
    certificates: Http,
    login: HeaderValue,
    /// One webhook id, or two while a webhook is being replaced.
    webhook_ids: Vec<String>,
    token: Mutex<Option<(HeaderValue, Instant)>>,
    public_keys: Mutex<HashMap<String, Certificate>>,
    mode: Mode,
}

impl std::fmt::Debug for PayPalGateway {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PayPalGateway")
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
struct Certificate {
    public_key: Vec<u8>,
    valid_from: i64,
    valid_until: i64,
}

impl PayPalGateway {
    pub(crate) fn new(
        mode: Mode,
        client_id: &str,
        client_secret: &Secret,
        webhook_ids: Vec<String>,
        test_endpoint: Option<Endpoint>,
    ) -> Result<Self, &'static str> {
        if webhook_ids
            .iter()
            .any(|id| !id.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        {
            return Err("a PayPal webhook id has only letters and digits");
        }
        let (api, certificates) = match (test_endpoint, mode) {
            (Some(_), Mode::Live) => return Err("live keys never go to a test address"),
            (Some(endpoint), Mode::Test) => (endpoint.clone(), endpoint),
            (None, Mode::Test) => (
                Endpoint::official("https://api-m.sandbox.paypal.com")?,
                Endpoint::official("https://api.sandbox.paypal.com")?,
            ),
            (None, Mode::Live) => (
                Endpoint::official("https://api-m.paypal.com")?,
                Endpoint::official("https://api.paypal.com")?,
            ),
        };
        let login = Secret::new(BASE64.encode(format!("{client_id}:{}", client_secret.expose())));
        Ok(Self {
            http: Http::new(P, api)?,
            certificates: Http::new(P, certificates)?,
            login: secret_header("Basic ", &login)?,
            webhook_ids,
            token: Mutex::new(None),
            public_keys: Mutex::new(HashMap::new()),
            mode,
        })
    }

    async fn authorization(&self, renew: bool) -> Result<HeaderValue, PaymentError> {
        let mut token = self.token.lock().await;
        if let (Some((value, until)), false) = (token.as_ref(), renew) {
            if Instant::now() < *until {
                return Ok(value.clone());
            }
        }
        let mut call = Call::new(Method::POST, "/v1/oauth2/token")
            .form(&[("grant_type", "client_credentials".to_owned())]);
        call.headers.insert(AUTHORIZATION, self.login.clone());
        let answer = self.http.send(&call).await?;
        let answer = Answer::new(P, &answer);
        let secret = Secret::new(answer.text("/access_token", "a login without a token")?);
        let lifetime = answer
            .json
            .get("expires_in")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let value = secret_header("Bearer ", &secret)
            .map_err(|_| answer.unexpected("a malformed token"))?;
        let until = Instant::now() + Duration::from_secs(lifetime.saturating_sub(60).min(32_400));
        *token = Some((value.clone(), until));
        Ok(value)
    }

    async fn send(&self, mut call: Call) -> Result<Value, PaymentError> {
        let authorization = self.authorization(false).await?;
        call.headers.insert(AUTHORIZATION, authorization);
        match self.http.send(&call).await {
            // The token was withdrawn early. Nothing was done; log in once more.
            Err(PaymentError::CredentialsRejected(_)) => {
                let authorization = self.authorization(true).await?;
                call.headers.insert(AUTHORIZATION, authorization);
                self.http.send(&call).await
            }
            result => result,
        }
    }

    async fn read_order(&self, order_id: &str) -> Result<Update, PaymentError> {
        let observed = now_millis();
        let path = format!("/v2/checkout/orders/{}", id(order_id)?);
        let order = self.send(Call::get(path)).await?;
        let order = Answer::new(P, &order);
        let order_id = order.id("/id")?;
        let mut facts = Facts {
            attempt_failed: Some(false),
            ..Facts::default()
        };
        let mut processing = false;

        for capture in order.list("/purchase_units/0/payments/captures") {
            let capture = order.at(capture);
            let capture_id = capture.id("/id")?;
            let amount = capture.decimal_money("/amount/value", "/amount/currency_code")?;
            match capture.find("/status") {
                Some(status @ ("COMPLETED" | "PARTIALLY_REFUNDED" | "REFUNDED")) => {
                    facts.charges.insert(
                        capture_id.to_owned(),
                        Charge {
                            amount,
                            state: ChargeState::Confirmed,
                        },
                    );
                    if status != "COMPLETED"
                        && order.list("/purchase_units/0/payments/refunds").is_empty()
                    {
                        self.add_unlisted_refund(capture_id, amount, status, &mut facts);
                    }
                }
                Some("PENDING") => processing = true,
                Some("DECLINED" | "FAILED") => facts.attempt_failed = Some(true),
                other => facts.flag("capture", other.unwrap_or("missing")),
            }
        }
        for refund in order.list("/purchase_units/0/payments/refunds") {
            let refund = order.at(refund);
            let state = refund_state(refund, &mut facts);
            facts.refunds.insert(
                refund.id("/id")?.to_owned(),
                Refund {
                    amount: refund.decimal_money("/amount/value", "/amount/currency_code")?,
                    state,
                    reference: refund
                        .find("/custom_id")
                        .and_then(|value| value.parse().ok()),
                },
            );
        }

        facts.checkout = Some(match order.find("/status") {
            Some("CREATED" | "SAVED" | "PAYER_ACTION_REQUIRED") => CheckoutState::Open,
            Some("APPROVED") => {
                facts.needs_capture = true;
                CheckoutState::Processing
            }
            Some("VOIDED") => CheckoutState::Cancelled,
            // Completed says nothing about success; the captures do.
            Some("COMPLETED") if !facts.charges.is_empty() => CheckoutState::Completed,
            Some("COMPLETED") if processing || facts.attempt_failed == Some(true) => {
                CheckoutState::Processing
            }
            other => {
                facts.flag("order", other.unwrap_or("missing"));
                CheckoutState::Open
            }
        });
        let captures: Vec<String> = facts.charges.keys().cloned().collect();
        for capture in &captures {
            match self.add_disputes(capture, &mut facts).await {
                // Only a missing order may end as "not found".
                Err(PaymentError::NotFound(_)) => {
                    return Err(order.unexpected("a dispute that cannot be read"))
                }
                result => result?,
            }
        }
        let lookup = Lookup {
            order: order
                .find("/purchase_units/0/custom_id")
                .and_then(|value| value.parse().ok()),
            checkout_id: Some(order_id.to_owned()),
            payment_id: captures.into_iter().next(),
        };
        Ok(update(
            P,
            self.mode,
            lookup,
            Basis::Snapshot(observed),
            facts,
        ))
    }

    /// The capture says it was refunded, but the order lists no refund.
    fn add_unlisted_refund(
        &self,
        capture_id: &str,
        amount: Money,
        status: &str,
        facts: &mut Facts,
    ) {
        if status == "REFUNDED" {
            facts.refunds.insert(
                format!("capture-{capture_id}"),
                Refund {
                    amount,
                    state: RefundState::Succeeded,
                    reference: None,
                },
            );
        } else {
            facts.flag("capture_without_refund", status);
        }
    }

    async fn add_disputes(&self, capture: &str, facts: &mut Facts) -> Result<(), PaymentError> {
        let path = format!("/v1/customer/disputes?page_size=50&disputed_transaction_id={capture}");
        let list = self.send(Call::get(path)).await?;
        let list = Answer::new(P, &list);
        for item in list.list("/items") {
            let dispute_id = list.at(item).id("/dispute_id")?;
            // Only the details name the outcome.
            let path = format!("/v1/customer/disputes/{dispute_id}");
            let details = self.send(Call::get(path)).await?;
            let details = Answer::new(P, &details);
            let mut amount =
                details.decimal_money("/dispute_amount/value", "/dispute_amount/currency_code")?;
            let state = match details.find("/status") {
                Some(
                    "OPEN"
                    | "WAITING_FOR_BUYER_RESPONSE"
                    | "WAITING_FOR_SELLER_RESPONSE"
                    | "UNDER_REVIEW",
                ) => DisputeState::Open,
                Some("RESOLVED") => match details.find("/dispute_outcome/outcome_code") {
                    Some("RESOLVED_BUYER_FAVOUR" | "ACCEPTED") => {
                        if details
                            .json
                            .pointer("/dispute_outcome/amount_refunded")
                            .is_some()
                        {
                            amount = details.decimal_money(
                                "/dispute_outcome/amount_refunded/value",
                                "/dispute_outcome/amount_refunded/currency_code",
                            )?;
                        }
                        DisputeState::Lost
                    }
                    Some("RESOLVED_SELLER_FAVOUR" | "DENIED" | "CANCELED_BY_BUYER") => {
                        DisputeState::Won
                    }
                    Some("NONE") => DisputeState::Closed,
                    // RESOLVED_WITH_PAYOUT does not say who was paid.
                    other => {
                        facts.flag("dispute_outcome", other.unwrap_or("missing"));
                        DisputeState::Open
                    }
                },
                other => {
                    facts.flag("dispute", other.unwrap_or("missing"));
                    DisputeState::Open
                }
            };
            facts.disputes.insert(
                dispute_id.to_owned(),
                Dispute {
                    amount,
                    state,
                    stage: 0,
                },
            );
        }
        Ok(())
    }

    /// Refund and dispute notices name only the capture.
    async fn read_capture(&self, capture: &str) -> Result<Option<Update>, PaymentError> {
        let path = format!("/v2/payments/captures/{}", id(capture)?);
        let capture = self.send(Call::get(path)).await?;
        match capture
            .pointer("/supplementary_data/related_ids/order_id")
            .and_then(Value::as_str)
        {
            Some(order) => self.read_order(order).await.map(Some),
            None => Ok(None),
        }
    }

    /// Accepts only addresses of PayPal's own certificate store.
    fn certificate_path(&self, address: &str) -> Result<String, WebhookError> {
        let refused = WebhookError::NotAuthentic;
        let url: Url = address.parse().map_err(|_| refused.clone())?;
        let base = &self.certificates.endpoint.base;
        let api = &self.http.endpoint.base;
        let known_host = url.origin() == base.origin() || url.origin() == api.origin();
        let plain = url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none();
        let path = url
            .path()
            .strip_prefix(base.path().trim_end_matches('/'))
            .unwrap_or_default();
        let name = path.strip_prefix(CERTIFICATE_PATH).unwrap_or_default();
        if known_host && plain && id(name).is_ok() {
            Ok(path.to_owned())
        } else {
            Err(refused)
        }
    }

    async fn certificate(&self, address: &str) -> Result<Certificate, WebhookError> {
        let path = self.certificate_path(address)?;
        if let Some(known) = self.public_keys.lock().await.get(&path) {
            return Ok(known.clone());
        }
        let pem = match self.certificates.send_raw(&Call::get(path.clone())).await {
            Ok(pem) => pem,
            Err(error @ PaymentError::Unavailable { .. }) => {
                return Err(WebhookError::CannotVerifyNow(error))
            }
            Err(_) => return Err(WebhookError::NotAuthentic),
        };
        let certificate = parse_certificate(&pem).ok_or(WebhookError::NotAuthentic)?;
        let mut known = self.public_keys.lock().await;
        if known.len() >= CERTIFICATES_KEPT {
            known.clear();
        }
        known.insert(path, certificate.clone());
        Ok(certificate)
    }

    async fn check_signature(
        &self,
        request: WebhookRequest<'_>,
        now: i64,
    ) -> Result<(), WebhookError> {
        let transmission = request.required("paypal-transmission-id")?;
        let time = request.required("paypal-transmission-time")?;
        let signature = request.required("paypal-transmission-sig")?;
        let address = request.required("paypal-cert-url")?;
        if request.required("paypal-auth-algo")? != "SHA256withRSA" {
            return Err(WebhookError::NotAuthentic);
        }
        let sent = DateTime::parse_from_rfc3339(time)
            .map_err(|_| WebhookError::Malformed("the transmission time"))?
            .timestamp();
        let signature = BASE64
            .decode(signature)
            .map_err(|_| WebhookError::Malformed("the signature header"))?;
        // Checked before the signature so that an old notice costs no download.
        // The time is part of the signed text, so it cannot be changed.
        if sent < now.saturating_sub(LONGEST_AGE_SECONDS)
            || sent > now.saturating_add(LONGEST_LEAD_SECONDS)
        {
            return Err(WebhookError::OutsideTolerance);
        }
        let certificate = self.certificate(address).await?;
        if !(certificate.valid_from..=certificate.valid_until).contains(&now) {
            return Err(WebhookError::NotAuthentic);
        }
        let key = ring::signature::UnparsedPublicKey::new(
            &ring::signature::RSA_PKCS1_2048_8192_SHA256,
            &certificate.public_key,
        );
        let checksum = crc32fast::hash(request.body);
        let valid = self.webhook_ids.iter().any(|webhook| {
            let message = format!("{transmission}|{time}|{webhook}|{checksum}");
            key.verify(message.as_bytes(), &signature).is_ok()
        });
        if valid {
            Ok(())
        } else {
            Err(WebhookError::NotAuthentic)
        }
    }
}

fn parse_certificate(pem: &[u8]) -> Option<Certificate> {
    let (_, pem) = x509_parser::pem::parse_x509_pem(pem).ok()?;
    let certificate = pem.parse_x509().ok()?;
    let validity = certificate.validity();
    Some(Certificate {
        public_key: certificate
            .public_key()
            .subject_public_key
            .data
            .as_ref()
            .to_vec(),
        valid_from: validity.not_before.timestamp(),
        valid_until: validity.not_after.timestamp(),
    })
}

fn refund_state(refund: Answer<'_>, facts: &mut Facts) -> RefundState {
    match refund.find("/status") {
        Some("COMPLETED") => RefundState::Succeeded,
        Some("PENDING") => RefundState::Pending,
        Some("FAILED" | "CANCELLED") => RefundState::Failed,
        other => {
            facts.flag("refund", other.unwrap_or("missing"));
            RefundState::Pending
        }
    }
}

/// The capture a refund belongs to: the last part of its `up` link. The link
/// itself is never opened.
fn refunded_capture(resource: Answer<'_>) -> Option<String> {
    let link = resource
        .list("/links")
        .iter()
        .find(|link| link.get("rel").and_then(Value::as_str) == Some("up"))?;
    let (path, capture) = link.get("href")?.as_str()?.rsplit_once('/')?;
    (path.ends_with("/v2/payments/captures") && id(capture).is_ok()).then(|| capture.to_owned())
}

#[async_trait]
impl PaymentGateway for PayPalGateway {
    fn provider(&self) -> Provider {
        P
    }

    fn mode(&self) -> Mode {
        self.mode
    }

    async fn create_checkout(&self, request: &CheckoutRequest) -> Result<Checkout, PaymentError> {
        request.validate(self.http.endpoint.is_test_override)?;
        let order = request.order.as_str();
        let body = json!({
            "intent": "CAPTURE",
            "purchase_units": [{
                "custom_id": order,
                // PayPal refuses a second payment with the same invoice id.
                "invoice_id": order,
                "description": request.description,
                "amount": {
                    "currency_code": request.amount.currency().code(),
                    "value": request.amount.to_wire_decimal(P)?,
                },
            }],
            "payment_source": { "paypal": { "experience_context": {
                "payment_method_preference": "IMMEDIATE_PAYMENT_REQUIRED",
                "shipping_preference": "NO_SHIPPING",
                "user_action": "PAY_NOW",
                "locale": request.locale.tag(),
                "return_url": request.return_url.as_str(),
                "cancel_url": request.cancel_url.as_str(),
            }}},
        });
        let call = Call::new(Method::POST, "/v2/checkout/orders")
            .json(&body)
            .header("paypal-request-id", &idempotency_key(P, "create", &[order]));
        let answer = self.send(call).await?;
        let answer = Answer::new(P, &answer);
        let address = answer
            .list("/links")
            .iter()
            .find(|link| link.get("rel").and_then(Value::as_str) == Some("payer-action"))
            .and_then(|link| link.get("href")?.as_str())
            .ok_or_else(|| answer.unexpected("a checkout without an address"))?;
        Ok(Checkout {
            checkout_id: answer.id("/id")?.to_owned(),
            redirect_url: self.http.endpoint.page_url(P, address, &["paypal.com"])?,
        })
    }

    async fn verify_webhook(
        &self,
        request: WebhookRequest<'_>,
        now: SystemTime,
    ) -> Result<Vec<Notice>, WebhookError> {
        request.check_size()?;
        self.check_signature(request, seconds(now)).await?;
        let event: Value = serde_json::from_slice(request.body)
            .map_err(|_| WebhookError::Malformed("the body is not JSON"))?;
        let event = Answer::new(P, &event);
        let malformed = |_| WebhookError::Malformed("the event has no usable id");
        let event_id = event.id("/id").map_err(malformed)?;
        let resource = event.at(event.json.get("resource").unwrap_or(&Value::Null));
        let kind = event.find("/event_type").unwrap_or_default();

        let mut lookup = Lookup::default();
        let mut flags = Facts::default();
        let subject = match kind {
            "CHECKOUT.ORDER.APPROVED"
            | "CHECKOUT.ORDER.COMPLETED"
            | "CHECKOUT.PAYMENT-APPROVAL.REVERSED" => {
                let path = if kind == "CHECKOUT.PAYMENT-APPROVAL.REVERSED" {
                    "/order_id"
                } else {
                    "/id"
                };
                let order = resource.id(path).map_err(malformed)?;
                lookup.checkout_id = Some(order.to_owned());
                Subject::Checkout(order.to_owned())
            }
            _ => {
                let capture =
                    if kind == "PAYMENT.CAPTURE.REFUNDED" || kind.starts_with("PAYMENT.REFUND.") {
                        refunded_capture(resource)
                    } else if kind.starts_with("PAYMENT.CAPTURE.") {
                        if kind == "PAYMENT.CAPTURE.REVERSED" {
                            // The capture has no such state, so the event is the
                            // only trace if no dispute explains it.
                            flags.flag("event", kind);
                        }
                        resource.id("/id").ok().map(str::to_owned)
                    } else if kind.starts_with("CUSTOMER.DISPUTE.") {
                        resource
                            .id("/disputed_transactions/0/seller_transaction_id")
                            .ok()
                            .map(str::to_owned)
                    } else {
                        return Ok(Vec::new());
                    };
                let capture =
                    capture.ok_or(WebhookError::Malformed("the event names no payment"))?;
                lookup.payment_id = Some(capture.clone());
                Subject::Payment(capture)
            }
        };
        Ok(vec![Notice {
            provider: P,
            mode: self.mode,
            event_key: Some(event_id.to_owned()),
            lookup,
            subject,
            flags,
        }])
    }

    async fn resolve(&self, notice: &Notice) -> Result<Option<Update>, PaymentError> {
        let found = match &notice.subject {
            Subject::Checkout(order) => self.read_order(order).await.map(Some),
            Subject::Payment(capture) => self.read_capture(capture).await,
            Subject::Facts(_) | Subject::Report(_) => Err(PaymentError::Unsupported),
        };
        crate::finish_resolve(self, notice, found)
    }

    async fn refresh(&self, record: &PaymentRecord) -> Result<Update, PaymentError> {
        check_record(self, record)?;
        self.read_order(checkout_of(record)?).await
    }

    async fn capture(&self, record: &PaymentRecord) -> Result<Update, PaymentError> {
        check_record(self, record)?;
        if record.cancel_requested() {
            return Err(PaymentError::NotAllowedNow("the order was cancelled"));
        }
        let order_id = id(checkout_of(record)?)?;
        // Look first: the approved amount must be the amount of our order.
        let path = format!("/v2/checkout/orders/{order_id}");
        let order = self.send(Call::get(path)).await?;
        let order = Answer::new(P, &order);
        if order.find("/status") != Some("APPROVED") {
            return self.read_order(order_id).await;
        }
        let approved = order.decimal_money(
            "/purchase_units/0/amount/value",
            "/purchase_units/0/amount/currency_code",
        )?;
        let ours = order.find("/purchase_units/0/custom_id") == Some(record.order().as_str())
            && order.list("/purchase_units").len() == 1;
        if approved != record.expected() || !ours {
            return Err(order.unexpected("an approved order that is not the one we made"));
        }
        let call = Call::new(
            Method::POST,
            format!("/v2/checkout/orders/{order_id}/capture"),
        )
        .json(&json!({}))
        .header(
            "paypal-request-id",
            &idempotency_key(P, "capture", &[order_id]),
        );
        match self.send(call).await {
            Ok(_) => {}
            Err(PaymentError::Rejected { code, .. })
                if code.as_deref() == Some("ORDER_ALREADY_CAPTURED") => {}
            Err(error) => return Err(error),
        }
        self.read_order(order_id).await
    }

    /// PayPal cannot cancel an order. It is given up on our side: it is never
    /// captured, so the buyer cannot be charged, and PayPal lets it lapse.
    async fn cancel_checkout(&self, record: &PaymentRecord) -> Result<Update, PaymentError> {
        check_record(self, record)?;
        let order_id = checkout_of(record)?;
        match self.read_order(order_id).await {
            Ok(current)
                if current.facts.checkout > Some(CheckoutState::Open)
                    && !current.facts.needs_capture
                    && current.facts.checkout != Some(CheckoutState::Cancelled) =>
            {
                return Err(PaymentError::NotAllowedNow("the checkout is finished"));
            }
            Ok(_) | Err(PaymentError::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
        let facts = Facts {
            checkout: Some(CheckoutState::Cancelled),
            cancel_requested: true,
            ..Facts::default()
        };
        let lookup = Lookup {
            order: Some(record.order().clone()),
            checkout_id: Some(order_id.to_owned()),
            payment_id: None,
        };
        Ok(update(P, self.mode, lookup, Basis::Event, facts))
    }

    async fn refund(
        &self,
        record: &PaymentRecord,
        request: &RefundRequest,
    ) -> Result<Update, PaymentError> {
        check_record(self, record)?;
        let capture = id(record.check_refund(request.amount)?)?;
        let reference = request.reference.as_str();
        let call = Call::new(
            Method::POST,
            format!("/v2/payments/captures/{capture}/refund"),
        )
        .json(&json!({
            "amount": {
                "currency_code": request.amount.currency().code(),
                "value": request.amount.to_wire_decimal(P)?,
            },
            "custom_id": reference,
        }))
        .header("prefer", "return=representation")
        .header(
            "paypal-request-id",
            &idempotency_key(P, "refund", &[record.order().as_str(), reference]),
        );
        let answer = self.send(call).await?;
        let answer = Answer::new(P, &answer);
        if answer.decimal_money("/amount/value", "/amount/currency_code")? != request.amount {
            return Err(answer.unexpected("a refund with another amount"));
        }
        let mut flags = Facts::default();
        let state = refund_state(answer, &mut flags);
        let refund_id = answer.id("/id")?.to_owned();
        let mut result = refund_update(self, record, request, refund_id, state);
        result.facts.unknown = flags.unknown;
        Ok(result)
    }
}
