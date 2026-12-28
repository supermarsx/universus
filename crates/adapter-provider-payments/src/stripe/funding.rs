//! An event is only a lookup hint. Read the bound Checkout session and the
//! current subscription, invoice and captured charge independently of its body.
use super::*;

pub struct FundingHint {
    pub event: String,
    pub reference: Option<String>,
    pub checkout: Option<String>,
    pub subscription: Option<String>,
    pub payment: Option<String>,
}

#[derive(Default)]
pub struct FundingState {
    pub customer: Option<String>,
    pub subscription: Option<String>,
    pub payment: Option<String>,
    pub invoice: Option<String>,
    pub paid_until: Option<i64>,
    pub paid: bool,
    pub closed: bool,
    pub cancelling: bool,
}

fn mismatch() -> PaymentError {
    PaymentError::UnexpectedResponse {
        provider: P,
        what: "funding identity or price mismatch",
    }
}

impl StripeGateway {
    pub fn funding_hint(
        &self,
        request: WebhookRequest<'_>,
        now: SystemTime,
    ) -> Result<Option<FundingHint>, WebhookError> {
        request.check_size()?;
        check_signature(
            request.required("stripe-signature")?,
            request.body,
            &self.webhook_secrets,
            seconds(now),
        )?;
        let body: Value = serde_json::from_slice(request.body)
            .map_err(|_| WebhookError::Malformed("invalid funding webhook"))?;
        let event = Answer::new(P, &body);
        self.check_mode(event)
            .map_err(|_| WebhookError::WrongMode)?;
        let malformed = WebhookError::Malformed("missing Stripe object");
        let object = event.at(&body["data"]["object"]);
        let mut hint = FundingHint {
            event: event.id("/id").map_err(|_| malformed.clone())?.to_owned(),
            reference: None,
            checkout: None,
            subscription: None,
            payment: None,
        };
        let kind = event.find("/type").unwrap_or_default();
        let get = |key| object.find(key).and_then(|v| id(v).ok()).map(str::to_owned);
        match object.find("/object") {
            Some("checkout.session") if kind.starts_with("checkout.session.") => {
                hint.checkout = get("/id");
                hint.reference = get("/metadata/funding_reference");
            }
            Some("subscription") if kind.starts_with("customer.subscription.") => {
                hint.subscription = get("/id");
                hint.reference = get("/metadata/funding_reference");
            }
            Some("invoice") if kind.starts_with("invoice.") => {
                hint.subscription = get("/parent/subscription_details/subscription");
                hint.reference = get("/parent/subscription_details/metadata/funding_reference");
            }
            Some("charge" | "dispute" | "refund")
                if kind.starts_with("charge.") || kind.starts_with("refund.") =>
            {
                hint.payment = get("/payment_intent");
            }
            _ => return Ok(None),
        }
        Ok(Some(hint))
    }

    fn funding_return(&self, address: &str) -> Result<(), PaymentError> {
        let url = url::Url::parse(address)
            .map_err(|_| PaymentError::InvalidRequest("invalid return URL"))?;
        if !url.username().is_empty()
            || url.password().is_some()
            || !(url.scheme() == "https"
                || (url.scheme() == "http"
                    && self.mode == Mode::Test
                    && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
        {
            return Err(PaymentError::InvalidRequest("insecure return URL"));
        }
        Ok(())
    }

    pub async fn funding_checkout(
        &self,
        reference: &str,
        kind: &str,
        cents: i64,
        currency: &str,
        return_url: &str,
        expires: i64,
    ) -> Result<Checkout, PaymentError> {
        self.funding_return(return_url)?;
        let label = match kind {
            "donation" => "Universus donation",
            "monthly" => "Universus monthly donation",
            "membership" => "Universus monthly membership",
            _ => return Err(PaymentError::InvalidRequest("invalid funding kind")),
        };
        let recurring = kind != "donation";
        let mut fields = vec![
            (
                "mode",
                if recurring { "subscription" } else { "payment" }.to_owned(),
            ),
            ("success_url", format!("{return_url}?result=success")),
            ("cancel_url", format!("{return_url}?result=cancel")),
            ("client_reference_id", reference.to_owned()),
            ("metadata[funding_reference]", reference.to_owned()),
            ("expires_at", expires.to_string()),
            ("payment_method_types[0]", "card".to_owned()),
            ("adaptive_pricing[enabled]", "false".to_owned()),
            (
                "line_items[0][price_data][product_data][name]",
                label.to_owned(),
            ),
            (
                "line_items[0][price_data][currency]",
                currency.to_ascii_lowercase(),
            ),
            ("line_items[0][price_data][unit_amount]", cents.to_string()),
            ("line_items[0][quantity]", "1".to_owned()),
        ];
        if recurring {
            fields.push((
                "line_items[0][price_data][recurring][interval]",
                "month".to_owned(),
            ));
            fields.push((
                "subscription_data[metadata][funding_reference]",
                reference.to_owned(),
            ));
        } else {
            fields.push((
                "payment_intent_data[metadata][funding_reference]",
                reference.to_owned(),
            ));
        }
        let call = self
            .call(Call::new(Method::POST, "/v1/checkout/sessions").form(&fields))
            .header(
                "idempotency-key",
                &idempotency_key(P, "funding", &[reference]),
            );
        let result = self.http.send(&call).await?;
        let answer = Answer::new(P, &result);
        self.check_funding_session(answer, reference, cents, currency, recurring)?;
        let mut domains = vec!["checkout.stripe.com"];
        domains.extend(self.checkout_domain.as_deref());
        Ok(Checkout {
            checkout_id: answer.id("/id")?.to_owned(),
            redirect_url: self.http.endpoint.page_url(
                P,
                answer.text("/url", "missing Checkout URL")?,
                &domains,
            )?,
        })
    }

    pub async fn funding_portal(
        &self,
        customer: &str,
        return_url: &str,
    ) -> Result<String, PaymentError> {
        self.funding_return(return_url)?;
        let result = self
            .http
            .send(&self.call(
                Call::new(Method::POST, "/v1/billing_portal/sessions").form(&[
                    ("customer", id(customer)?.to_owned()),
                    ("return_url", return_url.to_owned()),
                ]),
            ))
            .await?;
        let answer = Answer::new(P, &result);
        self.check_mode(answer)?;
        if answer.id("/customer")? != customer {
            return Err(mismatch());
        }
        Ok(self
            .http
            .endpoint
            .page_url(
                P,
                answer.text("/url", "missing billing portal URL")?,
                &["billing.stripe.com"],
            )?
            .to_string())
    }

    fn check_funding_session(
        &self,
        answer: Answer<'_>,
        reference: &str,
        cents: i64,
        currency: &str,
        recurring: bool,
    ) -> Result<(), PaymentError> {
        self.check_mode(answer)?;
        if answer.find("/client_reference_id") != Some(reference)
            || answer.find("/metadata/funding_reference") != Some(reference)
            || answer.find("/mode") != Some(if recurring { "subscription" } else { "payment" })
            || answer.json["amount_total"] != cents
            || answer.json["currency"] != currency.to_ascii_lowercase()
        {
            return Err(mismatch());
        }
        Ok(())
    }

    async fn captured(
        &self,
        payment: &str,
        cents: i64,
        currency: &str,
        customer: Option<&str>,
    ) -> Result<bool, PaymentError> {
        let raw = self
            .get(format!(
                "/v1/payment_intents/{}?expand[]=latest_charge",
                id(payment)?
            ))
            .await?;
        let pi = Answer::new(P, &raw);
        self.check_mode(pi)?;
        if pi.id("/id")? != payment || customer.is_some_and(|c| pi.find("/customer") != Some(c)) {
            return Err(mismatch());
        }
        if raw["status"] != "succeeded" {
            return Ok(false);
        }
        let charge = &raw["latest_charge"];
        self.check_mode(Answer::new(P, charge))?;
        Ok(raw["amount_received"] == cents
            && raw["currency"] == currency.to_ascii_lowercase()
            && charge["payment_intent"] == payment
            && charge["amount_captured"] == cents
            && charge["currency"] == currency.to_ascii_lowercase()
            && charge["paid"] == true
            && charge["amount_refunded"] == 0
            && charge["disputed"] == false)
    }

    /// Replacing a pending quote must make the old hosted page unpayable
    /// first. Stripe refuses expiration if a payment won the race.
    pub async fn expire_funding_checkout(
        &self,
        checkout: &str,
        reference: &str,
        cents: i64,
        currency: &str,
    ) -> Result<(), PaymentError> {
        let call = self
            .call(
                Call::new(
                    Method::POST,
                    format!("/v1/checkout/sessions/{}/expire", id(checkout)?),
                )
                .form(&[]),
            )
            .header(
                "idempotency-key",
                &idempotency_key(P, "expire-funding", &[reference, checkout]),
            );
        let result = self.http.send(&call).await?;
        let answer = Answer::new(P, &result);
        self.check_funding_session(answer, reference, cents, currency, true)?;
        if answer.id("/id")? != checkout || answer.find("/status") != Some("expired") {
            return Err(mismatch());
        }
        Ok(())
    }

    pub async fn funding_state(
        &self,
        checkout: &str,
        reference: &str,
        cents: i64,
        currency: &str,
        recurring: bool,
    ) -> Result<FundingState, PaymentError> {
        let raw = self
            .get(format!("/v1/checkout/sessions/{}", id(checkout)?))
            .await?;
        let session = Answer::new(P, &raw);
        self.check_funding_session(session, reference, cents, currency, recurring)?;
        if session.id("/id")? != checkout {
            return Err(mismatch());
        }
        let mut state = FundingState::default();
        match session.find("/status") {
            Some("expired") => {
                state.closed = true;
                return Ok(state);
            }
            Some("open") => return Ok(state),
            Some("complete") => {}
            _ => return Err(mismatch()),
        }
        if !recurring {
            let payment = session.id("/payment_intent")?;
            state.payment = Some(payment.to_owned());
            state.paid = raw["payment_status"] == "paid"
                && self.captured(payment, cents, currency, None).await?;
            state.closed = true;
            return Ok(state);
        }
        let customer = session.id("/customer")?;
        let subscription = session.id("/subscription")?;
        let raw = self
            .get(format!("/v1/subscriptions/{subscription}"))
            .await?;
        let sub = Answer::new(P, &raw);
        self.check_mode(sub)?;
        if sub.id("/id")? != subscription
            || sub.id("/customer")? != customer
            || sub.find("/metadata/funding_reference") != Some(reference)
        {
            return Err(mismatch());
        }
        state.customer = Some(customer.to_owned());
        state.subscription = Some(subscription.to_owned());
        state.closed = matches!(sub.find("/status"), Some("canceled" | "incomplete_expired"));
        state.cancelling = raw["cancel_at_period_end"] == true || raw["cancel_at"].is_i64();
        if raw["status"] != "active" {
            return Ok(state);
        }
        let invoice = sub.id("/latest_invoice")?;
        let raw_invoice = self.get(format!("/v1/invoices/{invoice}")).await?;
        let bill = Answer::new(P, &raw_invoice);
        self.check_mode(bill)?;
        if bill.id("/id")? != invoice
            || bill.id("/customer")? != customer
            || bill.id("/parent/subscription_details/subscription")? != subscription
        {
            return Err(mismatch());
        }
        state.invoice = Some(invoice.to_owned());
        let Some(end) = paid_period(
            &raw,
            &raw_invoice,
            cents,
            currency,
            seconds(SystemTime::now()),
        ) else {
            return Ok(state);
        };
        let payments = self
            .get(format!(
                "/v1/invoice_payments?invoice={invoice}&status=paid&limit=2"
            ))
            .await?;
        let list = Answer::new(P, &payments);
        let [payment] = list.list("/data") else {
            return Ok(state);
        };
        if payment["invoice"] != invoice
            || payment["amount_paid"] != cents
            || payment["currency"] != currency.to_ascii_lowercase()
            || payment["status"] != "paid"
            || payment["payment"]["type"] != "payment_intent"
        {
            return Ok(state);
        }
        let intent = list.at(payment).id("/payment/payment_intent")?;
        state.payment = Some(intent.to_owned());
        if self
            .captured(intent, cents, currency, Some(customer))
            .await?
        {
            state.paid = true;
            state.paid_until = Some(end);
        }
        Ok(state)
    }
}

fn paid_period(sub: &Value, invoice: &Value, cents: i64, currency: &str, now: i64) -> Option<i64> {
    let [item] = sub["items"]["data"].as_array()?.as_slice() else {
        return None;
    };
    let [line] = invoice["lines"]["data"].as_array()?.as_slice() else {
        return None;
    };
    let price = &item["price"];
    let start = line["period"]["start"].as_i64()?;
    let end = line["period"]["end"].as_i64()?;
    (sub["status"] == "active"
        && price["currency"] == currency.to_ascii_lowercase()
        && price["unit_amount"] == cents
        && price["recurring"]["interval"] == "month"
        && price["recurring"]["interval_count"] == 1
        && item["quantity"] == 1
        && item["current_period_start"] == start
        && item["current_period_end"] == end
        && invoice["status"] == "paid"
        && invoice["currency"] == currency.to_ascii_lowercase()
        && invoice["amount_paid"] == cents
        && invoice["amount_remaining"] == 0
        && line["amount"] == cents
        && line["currency"] == currency.to_ascii_lowercase()
        && price["id"].is_string()
        && line["pricing"]["price_details"]["price"] == price["id"]
        && start <= now
        && now < end
        && end.checked_sub(start)? <= 32 * 86400)
        .then_some(end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Gateways;
    use serde_json::json;

    #[test]
    fn funding_keys_are_separate_and_events_have_to_match_the_endpoint() {
        let settings = |pack: Option<&str>, fund: Option<&str>| {
            Gateways::from_settings(
                |name| {
                    Ok(match name {
                        "STRIPE_SECRET_KEY" => Some("sk_test_funding"),
                        "STRIPE_WEBHOOK_SECRETS" => pack,
                        "STRIPE_FUNDING_WEBHOOK_SECRET" => fund,
                        _ => None,
                    }
                    .map(str::to_owned))
                },
                "test",
            )
        };
        assert!(settings(Some("whsec_pack"), None).get(P).is_ok());
        assert!(settings(Some("whsec_pack"), Some("whsec_pack"))
            .funding()
            .is_none());
        let gates = settings(None, Some("whsec_fund"));
        assert!(gates.get(P).is_err());
        let gateway = gates.funding().unwrap();
        let now = SystemTime::now();
        let notice = |secret: &str, live: bool| {
            let raw=json!({"id":"evt_a","livemode":live,"type":"checkout.session.completed","data":{"object":{"object":"checkout.session","id":"cs_a","metadata":{"funding_reference":"ref_a"}}}}).to_string();
            let time = seconds(now);
            let mac = sign(secret, time, raw.as_bytes());
            gateway.funding_hint(
                WebhookRequest {
                    headers: &[("stripe-signature".into(), format!("t={time},v1={mac}"))],
                    body: raw.as_bytes(),
                },
                now,
            )
        };
        assert!(notice("whsec_pack", false).is_err());
        assert!(notice("whsec_fund", true).is_err());
        let hint = notice("whsec_fund", false).unwrap().unwrap();
        assert_eq!(hint.checkout.as_deref(), Some("cs_a"));
        assert_eq!(hint.reference.as_deref(), Some("ref_a"));
    }

    #[test]
    fn funding_only_accepts_the_current_paid_month_at_the_agreed_price() {
        let sub = json!({"status":"active","items":{"data":[{"price":{"id":"price_a","currency":"gbp","unit_amount":500,"recurring":{"interval":"month","interval_count":1}},"quantity":1,"current_period_start":1,"current_period_end":2592001}]}});
        let mut bill = json!({"status":"paid","currency":"gbp","amount_paid":500,"amount_remaining":0,
 "lines":{"data":[{"amount":500,"currency":"gbp","pricing":{"price_details":{"price":"price_a"}},"period":{"start":1,"end":2592001}}]}});
        assert_eq!(paid_period(&sub, &bill, 500, "GBP", 2), Some(2592001));
        assert_eq!(paid_period(&sub, &bill, 500, "EUR", 2), None);
        assert_eq!(paid_period(&sub, &bill, 600, "GBP", 2), None);
        assert_eq!(paid_period(&sub, &bill, 500, "GBP", 2592001), None);
        bill["lines"]["data"][0]["period"]["end"] = json!(2592002);
        assert_eq!(paid_period(&sub, &bill, 500, "GBP", 2), None);
    }
}
