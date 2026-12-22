//! Mollie Payments API with the hosted checkout.
//!
//! Source: docs.mollie.com, API v2, read 2026-12-22.
//!
//! The payment webhook carries an id and nothing else, and has no signature.
//! Mollie's documentation makes that the design: whoever sends the id, the
//! state is always read from Mollie with our key. A forged or repeated webhook
//! can therefore only cause a read. The signed "next-gen" webhooks are a
//! separate product, still called beta, and are refused here.

use std::time::SystemTime;

use async_trait::async_trait;
use reqwest::header::{HeaderValue, AUTHORIZATION};
use reqwest::Method;
use serde_json::{json, Value};

use crate::gateway::{
    check_record, checkout_of, idempotency_key, now_millis, refund_update, update, Subject,
};
use crate::http::{id, secret_header, Call, Endpoint, Http, Repeat};
use crate::json::Answer;
use crate::record::{Basis, Charge, ChargeState, CheckoutState, Facts, Lookup};
use crate::{
    Checkout, CheckoutRequest, Dispute, DisputeState, Mode, Notice, PaymentError, PaymentGateway,
    PaymentRecord, Provider, Refund, RefundRequest, RefundState, Secret, Update, WebhookError,
    WebhookRequest,
};

const P: Provider = Provider::Mollie;

#[derive(Debug)]
pub struct MollieGateway {
    http: Http,
    authorization: HeaderValue,
    mode: Mode,
}

impl MollieGateway {
    pub(crate) fn new(
        api_key: &Secret,
        test_endpoint: Option<Endpoint>,
    ) -> Result<Self, &'static str> {
        let mode = if api_key.expose().starts_with("live_") {
            Mode::Live
        } else if api_key.expose().starts_with("test_") {
            Mode::Test
        } else {
            return Err("the Mollie key must start with test_ or live_");
        };
        let endpoint = match test_endpoint {
            Some(_) if mode == Mode::Live => return Err("live keys never go to a test address"),
            Some(endpoint) => endpoint,
            None => Endpoint::official("https://api.mollie.com")?,
        };
        Ok(Self {
            http: Http::new(P, endpoint)?,
            authorization: secret_header("Bearer ", api_key)?,
            mode,
        })
    }

    async fn send(&self, mut call: Call) -> Result<Value, PaymentError> {
        call.headers
            .insert(AUTHORIZATION, self.authorization.clone());
        self.http.send(&call).await
    }

    fn check_mode(&self, answer: Answer<'_>) -> Result<(), PaymentError> {
        match (answer.find("/mode"), self.mode) {
            (Some("live"), Mode::Live) | (Some("test"), Mode::Test) => Ok(()),
            _ => Err(answer.unexpected("test and live mode mixed")),
        }
    }

    async fn read_payment(&self, payment_id: &str) -> Result<Update, PaymentError> {
        let observed = now_millis();
        let path = format!("/v2/payments/{}?embed=refunds,chargebacks", id(payment_id)?);
        let payment = self.send(Call::get(path)).await?;
        let payment = Answer::new(P, &payment);
        self.check_mode(payment)?;
        if payment.id("/id")? != payment_id {
            return Err(payment.unexpected("another payment than the one asked for"));
        }
        let mut facts = Facts {
            attempt_failed: Some(false),
            ..Facts::default()
        };
        facts.checkout = Some(match payment.find("/status") {
            Some("open") => CheckoutState::Open,
            Some("pending" | "authorized") => CheckoutState::Processing,
            Some("canceled") => CheckoutState::Cancelled,
            Some("expired") => CheckoutState::Expired,
            Some("failed") => {
                facts.attempt_failed = Some(true);
                CheckoutState::Processing
            }
            Some("paid") => {
                facts.charges.insert(
                    payment_id.to_owned(),
                    Charge {
                        amount: payment.decimal_money("/amount/value", "/amount/currency")?,
                        state: ChargeState::Confirmed,
                    },
                );
                CheckoutState::Completed
            }
            other => {
                facts.flag("status", other.unwrap_or("missing"));
                CheckoutState::Open
            }
        });
        // The totals must not speak of refunds that the lists leave out.
        for (total, list) in [
            ("/amountRefunded/value", "/_embedded/refunds"),
            ("/amountChargedBack/value", "/_embedded/chargebacks"),
        ] {
            let some = |value: &str| value.bytes().any(|byte| matches!(byte, b'1'..=b'9'));
            if payment.find(total).is_some_and(some) && payment.list(list).is_empty() {
                return Err(payment.unexpected("a refund or chargeback without details"));
            }
        }
        for refund in payment.list("/_embedded/refunds") {
            let refund = payment.at(refund);
            let state = refund_state(refund, &mut facts);
            facts.refunds.insert(
                refund.id("/id")?.to_owned(),
                Refund {
                    amount: refund.decimal_money("/amount/value", "/amount/currency")?,
                    state,
                    reference: refund
                        .find("/metadata/refund_reference")
                        .and_then(|value| value.parse().ok()),
                },
            );
        }
        for chargeback in payment.list("/_embedded/chargebacks") {
            let chargeback = payment.at(chargeback);
            // A chargeback at Mollie has already taken the money. It is final
            // unless Mollie reports a reversal.
            let reversed = chargeback.find("/reversedAt").is_some();
            facts.disputes.insert(
                chargeback.id("/id")?.to_owned(),
                Dispute {
                    amount: chargeback.decimal_money("/amount/value", "/amount/currency")?,
                    state: if reversed {
                        DisputeState::Won
                    } else {
                        DisputeState::Lost
                    },
                    stage: 0,
                },
            );
        }
        let lookup = Lookup {
            order: payment
                .find("/metadata/order_reference")
                .and_then(|value| value.parse().ok()),
            checkout_id: Some(payment_id.to_owned()),
            payment_id: Some(payment_id.to_owned()),
        };
        Ok(update(
            P,
            self.mode,
            lookup,
            Basis::Snapshot(observed),
            facts,
        ))
    }
}

fn refund_state(refund: Answer<'_>, facts: &mut Facts) -> RefundState {
    match refund.find("/status") {
        Some("refunded") => RefundState::Succeeded,
        Some("queued" | "pending" | "processing") => RefundState::Pending,
        Some("failed" | "canceled") => RefundState::Failed,
        other => {
            facts.flag("refund", other.unwrap_or("missing"));
            RefundState::Pending
        }
    }
}

#[async_trait]
impl PaymentGateway for MollieGateway {
    fn provider(&self) -> Provider {
        P
    }

    fn mode(&self) -> Mode {
        self.mode
    }

    async fn create_checkout(&self, request: &CheckoutRequest) -> Result<Checkout, PaymentError> {
        request.validate(self.http.endpoint.is_test_override)?;
        let order = request.order.as_str();
        let call = Call::new(Method::POST, "/v2/payments")
            .json(&json!({
                "amount": {
                    "currency": request.amount.currency().code(),
                    "value": request.amount.to_wire_decimal(P)?,
                },
                "description": request.description,
                "redirectUrl": request.return_url.as_str(),
                "cancelUrl": request.cancel_url.as_str(),
                "webhookUrl": request.webhook_url.as_str(),
                "locale": request.locale.tag().replace('-', "_"),
                "metadata": { "order_reference": order },
            }))
            .header("idempotency-key", &idempotency_key(P, "create", &[order]));
        let payment = self.send(call).await?;
        let payment = Answer::new(P, &payment);
        self.check_mode(payment)?;
        if payment.decimal_money("/amount/value", "/amount/currency")? != request.amount {
            return Err(payment.unexpected("a checkout with another amount"));
        }
        Ok(Checkout {
            checkout_id: payment.id("/id")?.to_owned(),
            redirect_url: self.http.endpoint.page_url(
                P,
                payment.text("/_links/checkout/href", "a checkout without an address")?,
                &["mollie.com"],
            )?,
        })
    }

    async fn verify_webhook(
        &self,
        request: WebhookRequest<'_>,
        _now: SystemTime,
    ) -> Result<Vec<Notice>, WebhookError> {
        request.check_size()?;
        let mut ids = url::form_urlencoded::parse(request.body)
            .filter(|(name, _)| name == "id")
            .map(|(_, value)| value.into_owned());
        let payment = match (ids.next(), ids.next()) {
            (Some(payment), None) if payment.starts_with("tr_") && id(&payment).is_ok() => payment,
            _ => return Err(WebhookError::Malformed("the body is not one payment id")),
        };
        Ok(vec![Notice {
            provider: P,
            mode: self.mode,
            event_key: None,
            lookup: Lookup {
                order: None,
                checkout_id: Some(payment.clone()),
                payment_id: Some(payment.clone()),
            },
            subject: Subject::Payment(payment),
            flags: Facts::default(),
        }])
    }

    async fn resolve(&self, notice: &Notice) -> Result<Option<Update>, PaymentError> {
        let found = match &notice.subject {
            Subject::Payment(payment) => self.read_payment(payment).await.map(Some),
            _ => Err(PaymentError::Unsupported),
        };
        crate::finish_resolve(self, notice, found)
    }

    async fn refresh(&self, record: &PaymentRecord) -> Result<Update, PaymentError> {
        check_record(self, record)?;
        self.read_payment(checkout_of(record)?).await
    }

    async fn cancel_checkout(&self, record: &PaymentRecord) -> Result<Update, PaymentError> {
        check_record(self, record)?;
        let payment = id(checkout_of(record)?)?;
        let call = Call::new(Method::DELETE, format!("/v2/payments/{payment}"));
        match self.send(call).await {
            Ok(_) | Err(PaymentError::Rejected { .. }) => {}
            Err(error) => return Err(error),
        }
        let mut result = self.read_payment(payment).await?;
        if !matches!(
            result.facts.checkout,
            Some(CheckoutState::Cancelled | CheckoutState::Expired)
        ) {
            return Err(PaymentError::NotAllowedNow(
                "Mollie does not allow this payment to be cancelled now",
            ));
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
        // Mollie's refund guide says not to repeat a refund automatically when
        // the connection broke, although its idempotency guide would allow it.
        // The stricter one is followed: such a refund ends as "outcome unknown".
        let call = Call::new(Method::POST, format!("/v2/payments/{payment}/refunds"))
            .json(&json!({
                "amount": {
                    "currency": request.amount.currency().code(),
                    "value": request.amount.to_wire_decimal(P)?,
                },
                "description": format!("Refund {reference}"),
                "metadata": { "order_reference": order, "refund_reference": reference },
            }))
            .header(
                "idempotency-key",
                &idempotency_key(P, "refund", &[order, reference]),
            )
            .repeat(Repeat::IfNotPerformed);
        let answer = self.send(call).await?;
        let answer = Answer::new(P, &answer);
        if answer.decimal_money("/amount/value", "/amount/currency")? != request.amount {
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
