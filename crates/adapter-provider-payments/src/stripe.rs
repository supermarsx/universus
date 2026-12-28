//! Stripe Checkout, hosted page.
//!
//! Source: docs.stripe.com, API version 2026-12-16.endive, read 2026-12-22.

use std::time::SystemTime;
mod funding;
pub use funding::{FundingHint, FundingState};

use async_trait::async_trait;
use hmac::{Hmac, Mac};
use reqwest::header::{HeaderValue, AUTHORIZATION};
use reqwest::Method;
use serde_json::Value;
use sha2::Sha256;

use crate::gateway::{
    check_record, checkout_of, idempotency_key, now_millis, refund_update, seconds, update, Subject,
};
use crate::http::{id, secret_header, Call, Endpoint, Http};
use crate::json::Answer;
use crate::record::{Basis, Charge, ChargeState, CheckoutState, Facts, Lookup};
use crate::{
    Checkout, CheckoutRequest, Dispute, DisputeState, Locale, Mode, Notice, PaymentError,
    PaymentGateway, PaymentRecord, Provider, Refund, RefundRequest, RefundState, Secret, Update,
    WebhookError, WebhookRequest,
};

pub(crate) const API_VERSION: &str = "2026-12-16.endive";
const OFFICIAL: &str = "https://api.stripe.com";
/// Stripe's libraries allow five minutes.
const TOLERANCE_SECONDS: i64 = 300;
const P: Provider = Provider::Stripe;

#[derive(Debug)]
pub struct StripeGateway {
    http: Http,
    authorization: HeaderValue,
    /// One secret, or two while the endpoint's secret is being rolled.
    webhook_secrets: Vec<Secret>,
    /// A custom checkout domain, if the account has one.
    checkout_domain: Option<String>,
    mode: Mode,
}

impl StripeGateway {
    pub(crate) fn new(
        api_key: &Secret,
        webhook_secrets: Vec<Secret>,
        checkout_domain: Option<String>,
        test_endpoint: Option<Endpoint>,
    ) -> Result<Self, &'static str> {
        let key = api_key.expose();
        let mode = if key.starts_with("sk_live_") || key.starts_with("rk_live_") {
            Mode::Live
        } else if key.starts_with("sk_test_") || key.starts_with("rk_test_") {
            Mode::Test
        } else {
            return Err("the Stripe key must start with sk_ or rk_, then test_ or live_");
        };
        if webhook_secrets
            .iter()
            .any(|secret| !secret.expose().starts_with("whsec_"))
        {
            return Err("a Stripe webhook secret must start with whsec_");
        }
        let endpoint = match test_endpoint {
            Some(_) if mode == Mode::Live => return Err("live keys never go to a test address"),
            Some(endpoint) => endpoint,
            None => Endpoint::official(OFFICIAL)?,
        };
        Ok(Self {
            http: Http::new(P, endpoint)?,
            authorization: secret_header("Bearer ", api_key)?,
            webhook_secrets,
            checkout_domain,
            mode,
        })
    }

    fn call(&self, mut call: Call) -> Call {
        call.headers
            .insert(AUTHORIZATION, self.authorization.clone());
        call.header("stripe-version", API_VERSION)
    }

    async fn get(&self, path: String) -> Result<Value, PaymentError> {
        self.http.send(&self.call(Call::get(path))).await
    }

    fn check_mode(&self, answer: Answer<'_>) -> Result<(), PaymentError> {
        let live = answer.json.get("livemode").and_then(Value::as_bool);
        if live == Some(self.mode == Mode::Live) {
            Ok(())
        } else {
            Err(answer.unexpected("test and live mode mixed"))
        }
    }

    async fn read_session(&self, session_id: &str) -> Result<Update, PaymentError> {
        let observed = now_millis();
        let path = format!("/v1/checkout/sessions/{}", id(session_id)?);
        let session = self.get(path).await?;
        self.session_update(&session, observed).await
    }

    /// Reads refunds and disputes too, so the result is the full state.
    async fn session_update(&self, session: &Value, observed: i64) -> Result<Update, PaymentError> {
        let session = Answer::new(P, session);
        self.check_mode(session)?;
        let session_id = session.id("/id")?;
        let mut facts = Facts::default();
        let mut failed = false;
        let payment_id = match session.find("/payment_intent") {
            Some(value) => Some(id(value)?),
            None => None,
        };

        match session.find("/payment_status") {
            Some("paid") => {
                let payment = payment_id
                    .ok_or_else(|| session.unexpected("a paid session without a payment"))?;
                facts.charges.insert(
                    payment.to_owned(),
                    Charge {
                        amount: session.integer_money("/amount_total", "/currency")?,
                        state: ChargeState::Confirmed,
                    },
                );
            }
            Some("unpaid") => {}
            other => facts.flag("payment_status", other.unwrap_or("missing")),
        }
        facts.checkout = match session.find("/status") {
            Some("open") => Some(CheckoutState::Open),
            Some("expired") => Some(CheckoutState::Expired),
            Some("complete") if !facts.charges.is_empty() => Some(CheckoutState::Completed),
            Some("complete") => {
                // A slow payment method. Only the payment itself says whether
                // it is still on its way or has failed.
                if let Some(payment) = payment_id {
                    let intent = self.get(format!("/v1/payment_intents/{payment}")).await?;
                    match intent.get("status").and_then(Value::as_str) {
                        Some("processing" | "requires_action" | "requires_confirmation") => {}
                        // The session catches up a moment later.
                        Some("succeeded") => {}
                        Some("requires_payment_method" | "canceled") => failed = true,
                        other => facts.flag("payment_intent", other.unwrap_or("missing")),
                    }
                }
                Some(CheckoutState::Processing)
            }
            other => {
                facts.flag("status", other.unwrap_or("missing"));
                Some(CheckoutState::Open)
            }
        };
        facts.attempt_failed = Some(failed);

        if let (Some(payment), false) = (payment_id, facts.charges.is_empty()) {
            self.add_refunds(payment, &mut facts).await?;
            self.add_disputes(payment, &mut facts).await?;
        }
        let order = session
            .find("/client_reference_id")
            .and_then(|value| value.parse().ok());
        let lookup = Lookup {
            order,
            checkout_id: Some(session_id.to_owned()),
            payment_id: payment_id.map(str::to_owned),
        };
        Ok(update(
            P,
            self.mode,
            lookup,
            Basis::Snapshot(observed),
            facts,
        ))
    }

    async fn list(&self, path: String) -> Result<Value, PaymentError> {
        let list = self.get(path).await?;
        if list.get("has_more").and_then(Value::as_bool) != Some(false) {
            return Err(Answer::new(P, &list).unexpected("a list with more than one page"));
        }
        Ok(list)
    }

    async fn add_refunds(&self, payment: &str, facts: &mut Facts) -> Result<(), PaymentError> {
        let list = self
            .list(format!("/v1/refunds?limit=100&payment_intent={payment}"))
            .await?;
        let list = Answer::new(P, &list);
        for item in list.list("/data") {
            let item = list.at(item);
            let state = refund_state(item, facts);
            let refund = Refund {
                amount: item.integer_money("/amount", "/currency")?,
                state,
                reference: item
                    .find("/metadata/refund_reference")
                    .and_then(|value| value.parse().ok()),
            };
            facts.refunds.insert(item.id("/id")?.to_owned(), refund);
        }
        Ok(())
    }

    async fn add_disputes(&self, payment: &str, facts: &mut Facts) -> Result<(), PaymentError> {
        let list = self
            .list(format!("/v1/disputes?limit=100&payment_intent={payment}"))
            .await?;
        let list = Answer::new(P, &list);
        for item in list.list("/data") {
            let item = list.at(item);
            let state = match item.find("/status") {
                Some("warning_needs_response" | "warning_under_review") => DisputeState::Inquiry,
                Some("warning_closed" | "prevented") => DisputeState::Closed,
                Some(
                    "needs_response"
                    | "under_review"
                    | "appeal_needs_response"
                    | "appeal_under_review",
                ) => DisputeState::Open,
                Some("won") => DisputeState::Won,
                Some("lost") => DisputeState::Lost,
                other => {
                    facts.flag("dispute", other.unwrap_or("missing"));
                    DisputeState::Open
                }
            };
            let dispute = Dispute {
                amount: item.integer_money("/amount", "/currency")?,
                state,
                stage: 0,
            };
            facts.disputes.insert(item.id("/id")?.to_owned(), dispute);
        }
        Ok(())
    }

    /// Refund and dispute events name only the payment.
    async fn read_payment(&self, payment: &str) -> Result<Option<Update>, PaymentError> {
        let observed = now_millis();
        let path = format!(
            "/v1/checkout/sessions?limit=1&payment_intent={}",
            id(payment)?
        );
        let list = self.get(path).await?;
        match Answer::new(P, &list).list("/data").first() {
            Some(session) => self.session_update(session, observed).await.map(Some),
            // A payment that was not made through Checkout is not ours.
            None => Ok(None),
        }
    }
}

fn refund_state(item: Answer<'_>, facts: &mut Facts) -> RefundState {
    match item.find("/status") {
        Some("succeeded") => RefundState::Succeeded,
        Some("pending" | "requires_action") => RefundState::Pending,
        Some("failed" | "canceled") => RefundState::Failed,
        other => {
            facts.flag("refund", other.unwrap_or("missing"));
            RefundState::Pending
        }
    }
}

/// `Stripe-Signature: t=...,v1=...,v1=...`. Other entries are ignored.
fn check_signature(
    header: &str,
    body: &[u8],
    secrets: &[Secret],
    now: i64,
) -> Result<(), WebhookError> {
    let mut time = None;
    let mut signatures = Vec::new();
    for entry in header.split(',') {
        match entry.trim().split_once('=') {
            Some(("t", value)) => {
                let valid = value.bytes().all(|byte| byte.is_ascii_digit());
                if time.is_some() || !valid {
                    return Err(WebhookError::Malformed("the signature header"));
                }
                time = Some(value);
            }
            Some(("v1", value)) => signatures.extend(hex::decode(value).ok()),
            _ => {}
        }
    }
    let time = time.ok_or(WebhookError::Malformed("the signature header"))?;
    let valid = signatures.iter().take(8).any(|signature| {
        secrets.iter().any(|secret| {
            Hmac::<Sha256>::new_from_slice(secret.expose().as_bytes()).is_ok_and(|mut mac| {
                mac.update(time.as_bytes());
                mac.update(b".");
                mac.update(body);
                // Compares in constant time.
                mac.verify_slice(signature).is_ok()
            })
        })
    });
    if !valid {
        return Err(WebhookError::NotAuthentic);
    }
    let time: i64 = time
        .parse()
        .map_err(|_| WebhookError::Malformed("the signature header"))?;
    if now.abs_diff(time) > TOLERANCE_SECONDS as u64 {
        return Err(WebhookError::OutsideTolerance);
    }
    Ok(())
}

#[async_trait]
impl PaymentGateway for StripeGateway {
    fn provider(&self) -> Provider {
        P
    }

    fn mode(&self) -> Mode {
        self.mode
    }

    async fn create_checkout(&self, request: &CheckoutRequest) -> Result<Checkout, PaymentError> {
        request.validate(self.http.endpoint.is_test_override)?;
        let order = request.order.as_str().to_owned();
        let mut fields = vec![
            ("mode", "payment".to_owned()),
            ("success_url", request.return_url.to_string()),
            ("cancel_url", request.cancel_url.to_string()),
            ("client_reference_id", order.clone()),
            ("metadata[order_reference]", order.clone()),
            (
                "payment_intent_data[metadata][order_reference]",
                order.clone(),
            ),
            ("line_items[0][quantity]", "1".to_owned()),
            (
                "line_items[0][price_data][currency]",
                request.amount.currency().code().to_ascii_lowercase(),
            ),
            (
                "line_items[0][price_data][unit_amount]",
                request.amount.to_wire_integer(P)?.to_string(),
            ),
            (
                "line_items[0][price_data][product_data][name]",
                request.description.clone(),
            ),
            (
                "locale",
                match request.locale {
                    // `pt` is European Portuguese; Brazil has its own `pt-BR`.
                    Locale::PtPt => "pt",
                    Locale::EnUs => "en",
                    Locale::EsEs => "es",
                    Locale::FrFr => "fr",
                    Locale::DeDe => "de",
                    Locale::ItIt => "it",
                }
                .to_owned(),
            ),
        ];
        if let Some(time) = request.expires_at {
            fields.push(("expires_at", time.to_string()));
        }
        let call = self
            .call(Call::new(Method::POST, "/v1/checkout/sessions").form(&fields))
            .header("idempotency-key", &idempotency_key(P, "create", &[&order]));
        let session = self.http.send(&call).await?;
        let session = Answer::new(P, &session);
        self.check_mode(session)?;
        if session.integer_money("/amount_total", "/currency")? != request.amount {
            return Err(session.unexpected("a checkout with another amount"));
        }
        let mut domains = vec!["stripe.com"];
        domains.extend(self.checkout_domain.as_deref());
        Ok(Checkout {
            checkout_id: session.id("/id")?.to_owned(),
            redirect_url: self.http.endpoint.page_url(
                P,
                session.text("/url", "a checkout without an address")?,
                &domains,
            )?,
        })
    }

    async fn verify_webhook(
        &self,
        request: WebhookRequest<'_>,
        now: SystemTime,
    ) -> Result<Vec<Notice>, WebhookError> {
        request.check_size()?;
        let header = request.required("stripe-signature")?;
        check_signature(header, request.body, &self.webhook_secrets, seconds(now))?;

        let event: Value = serde_json::from_slice(request.body)
            .map_err(|_| WebhookError::Malformed("the body is not JSON"))?;
        let event = Answer::new(P, &event);
        self.check_mode(event)
            .map_err(|_| WebhookError::WrongMode)?;
        let malformed = |_| WebhookError::Malformed("the event has no usable id");
        let event_id = event.id("/id").map_err(malformed)?;
        let kind = event.find("/type").unwrap_or_default();
        let object = event.find("/data/object/object").unwrap_or_default();

        let mut lookup = Lookup::default();
        let subject = if kind.starts_with("checkout.session.") && object == "checkout.session" {
            let session = event.id("/data/object/id").map_err(malformed)?;
            lookup.checkout_id = Some(session.to_owned());
            lookup.order = event
                .find("/data/object/client_reference_id")
                .and_then(|value| value.parse().ok());
            Subject::Checkout(session.to_owned())
        } else if ["refund.", "charge.refund", "charge.dispute."]
            .iter()
            .any(|prefix| kind.starts_with(prefix))
        {
            // Refunds, disputes and charges all name their payment.
            match event.find("/data/object/payment_intent") {
                Some(payment) => {
                    let payment = id(payment).map_err(malformed)?;
                    lookup.payment_id = Some(payment.to_owned());
                    Subject::Payment(payment.to_owned())
                }
                None => return Ok(Vec::new()),
            }
        } else {
            return Ok(Vec::new());
        };
        Ok(vec![Notice {
            provider: P,
            mode: self.mode,
            event_key: Some(event_id.to_owned()),
            lookup,
            subject,
            flags: Facts::default(),
        }])
    }

    async fn resolve(&self, notice: &Notice) -> Result<Option<Update>, PaymentError> {
        let found = match &notice.subject {
            Subject::Checkout(session) => self.read_session(session).await.map(Some),
            Subject::Payment(payment) => self.read_payment(payment).await,
            Subject::Facts(_) | Subject::Report(_) => Err(PaymentError::Unsupported),
        };
        crate::finish_resolve(self, notice, found)
    }

    async fn refresh(&self, record: &PaymentRecord) -> Result<Update, PaymentError> {
        check_record(self, record)?;
        self.read_session(checkout_of(record)?).await
    }

    async fn cancel_checkout(&self, record: &PaymentRecord) -> Result<Update, PaymentError> {
        check_record(self, record)?;
        let session = id(checkout_of(record)?)?;
        let key = idempotency_key(P, "expire", &[session]);
        let call = self
            .call(Call::new(
                Method::POST,
                format!("/v1/checkout/sessions/{session}/expire"),
            ))
            .header("idempotency-key", &key);
        match self.http.send(&call).await {
            // A refusal means it is not open any more. Even a success can be
            // the repeated answer to an earlier call, so only the state counts.
            Ok(_) | Err(PaymentError::Rejected { .. }) => {}
            Err(error) => return Err(error),
        }
        let mut result = self.read_session(session).await?;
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
        let payment = record.check_refund(request.amount)?;
        let order = record.order().as_str();
        let reference = request.reference.as_str();
        let call = self
            .call(Call::new(Method::POST, "/v1/refunds").form(&[
                ("payment_intent", payment.to_owned()),
                ("amount", request.amount.to_wire_integer(P)?.to_string()),
                ("metadata[order_reference]", order.to_owned()),
                ("metadata[refund_reference]", reference.to_owned()),
            ]))
            .header(
                "idempotency-key",
                &idempotency_key(P, "refund", &[order, reference]),
            );
        let answer = self.http.send(&call).await?;
        let answer = Answer::new(P, &answer);
        if answer.integer_money("/amount", "/currency")? != request.amount {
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

/// A `Stripe-Signature` header, for tests.
#[cfg(any(test, feature = "fakes"))]
pub(crate) fn sign(secret: &str, time: i64, body: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("any key length works");
    mac.update(format!("{time}.").as_bytes());
    mac.update(body);
    hex::encode(mac.finalize().into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_798_765_432;

    fn secrets(names: &[&str]) -> Vec<Secret> {
        names.iter().map(|name| Secret::new(*name)).collect()
    }

    #[test]
    fn signature_rules() {
        let body = br#"{"id":"evt_1"}"#;
        let good = sign("whsec_new", NOW, body);
        let old = sign("whsec_old", NOW, body);
        let both = secrets(&["whsec_new", "whsec_old"]);
        let check =
            |header: &str, secrets: &[Secret], now| check_signature(header, body, secrets, now);

        // While a secret is rolled there are two signatures and two secrets.
        for header in [
            format!("t={NOW},v1={good}"),
            format!("t={NOW},v1={old}"),
            format!("t={NOW},v1={},v1={good},v0=zz,secret=x", "0".repeat(64)),
        ] {
            assert_eq!(check(&header, &both, NOW), Ok(()), "{header}");
        }
        assert_eq!(
            check(&format!("t={NOW},v1={old}"), &secrets(&["whsec_new"]), NOW),
            Err(WebhookError::NotAuthentic)
        );
        // Only v1 counts, or an attacker could choose a weaker scheme.
        assert_eq!(
            check(&format!("t={NOW},v0={good}"), &both, NOW),
            Err(WebhookError::NotAuthentic)
        );
        // The time is signed too.
        assert_eq!(
            check(&format!("t={},v1={good}", NOW + 1), &both, NOW),
            Err(WebhookError::NotAuthentic)
        );
        let header = format!("t={NOW},v1={good}");
        assert_eq!(check(&header, &both, NOW + 300), Ok(()));
        for now in [NOW + 301, NOW - 301] {
            assert_eq!(
                check(&header, &both, now),
                Err(WebhookError::OutsideTolerance)
            );
        }
        for header in ["", "v1=00", "t=1,t=2,v1=00", "t=-5,v1=00"] {
            assert!(matches!(
                check(header, &both, NOW),
                Err(WebhookError::Malformed(_))
            ));
        }
    }
}
