use std::fmt;
use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

use crate::record::{Basis, Facts, Lookup, Update};
use crate::{Money, PaymentError, PaymentRecord, WebhookError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Stripe,
    PayPal,
    Adyen,
    Mollie,
}

impl Provider {
    pub const ALL: [Self; 4] = [Self::Stripe, Self::PayPal, Self::Adyen, Self::Mollie];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stripe => "stripe",
            Self::PayPal => "paypal",
            Self::Adyen => "adyen",
            Self::Mollie => "mollie",
        }
    }

    /// How long the gateway recognises a repeated request by its key. After
    /// this, refresh the payment before repeating anything.
    pub fn idempotency_window(self) -> Duration {
        const HOUR: u64 = 3600;
        Duration::from_secs(match self {
            Self::Stripe => 24 * HOUR,
            // PayPal gives 45 days for refunds and names no time for orders.
            // Adyen names no time. One hour is the shortest anyone promises.
            Self::PayPal | Self::Adyen | Self::Mollie => HOUR,
        })
    }
}

impl fmt::Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Stripe => "Stripe",
            Self::PayPal => "PayPal",
            Self::Adyen => "Adyen",
            Self::Mollie => "Mollie",
        })
    }
}

impl FromStr for Provider {
    type Err = PaymentError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|provider| provider.as_str() == name)
            .ok_or(PaymentError::InvalidRequest("unknown payment provider"))
    }
}

/// Whether real money moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Test,
    Live,
}

macro_rules! reference {
    ($(#[$doc:meta])* $name:ident, $min:literal, $max:literal, $error:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl FromStr for $name {
            type Err = PaymentError;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                let allowed = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';
                if ($min..=$max).contains(&value.len()) && value.bytes().all(allowed) {
                    Ok(Self(value.to_owned()))
                } else {
                    Err(PaymentError::InvalidRequest($error))
                }
            }
        }

        impl TryFrom<String> for $name {
            type Error = PaymentError;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                value.parse()
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }
    };
}

reference!(
    /// Our id of one order: 3 to 40 of `A-Z a-z 0-9 - _`, unique for ever.
    ///
    /// It goes to the gateway and comes back in notices, so put the universe
    /// or shard in it, and nothing personal.
    OrderReference, 3, 40, "an order reference is 3 to 40 letters, digits, - or _"
);
reference!(
    /// Our id of one refund: 1 to 36 of `A-Z a-z 0-9 - _`, unique per order.
    RefundReference, 1, 36, "a refund reference is 1 to 36 letters, digits, - or _"
);

/// Language of the gateway's page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Locale {
    #[serde(rename = "pt-PT")]
    PtPt,
    #[serde(rename = "en-US")]
    EnUs,
    #[serde(rename = "es-ES")]
    EsEs,
    #[serde(rename = "fr-FR")]
    FrFr,
    #[serde(rename = "de-DE")]
    DeDe,
    #[serde(rename = "it-IT")]
    ItIt,
}

impl Locale {
    pub(crate) fn tag(self) -> &'static str {
        match self {
            Self::PtPt => "pt-PT",
            Self::EnUs => "en-US",
            Self::EsEs => "es-ES",
            Self::FrFr => "fr-FR",
            Self::DeDe => "de-DE",
            Self::ItIt => "it-IT",
        }
    }
}

/// A new checkout. Every value comes from the server, none from the browser.
///
/// Store the values before the first call. A repeated call must send exactly
/// the same ones, or the gateway refuses the repeated key.
#[derive(Debug, Clone)]
pub struct CheckoutRequest {
    pub order: OrderReference,
    pub amount: Money,
    /// Shown to the buyer, up to 127 characters. Nothing personal.
    pub description: String,
    /// Where the browser goes afterwards. Its arrival proves nothing.
    pub return_url: Url,
    pub cancel_url: Url,
    /// Our public webhook address. Only Mollie takes it with the payment; the
    /// other gateways have it in their dashboard.
    pub webhook_url: Url,
    pub locale: Locale,
    /// Unix seconds, 30 minutes to 24 hours ahead. Only Stripe and Adyen take it.
    pub expires_at: Option<i64>,
}

/// A page at the gateway, ready for the buyer.
#[derive(Clone)]
pub struct Checkout {
    pub checkout_id: String,
    /// Redirect the buyer here. The address gives access to the checkout, so
    /// it is left out of `Debug`.
    pub redirect_url: Url,
}

impl fmt::Debug for Checkout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Checkout")
            .field("checkout_id", &self.checkout_id)
            .field("redirect_url", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct RefundRequest {
    pub reference: RefundReference,
    pub amount: Money,
}

/// A webhook exactly as it arrived.
#[derive(Clone, Copy)]
pub struct WebhookRequest<'a> {
    /// All headers, repeated ones included. Case does not matter.
    pub headers: &'a [(String, String)],
    /// The body before any parsing.
    pub body: &'a [u8],
}

impl fmt::Debug for WebhookRequest<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebhookRequest")
            .field("headers", &self.headers.len())
            .field("body_bytes", &self.body.len())
            .finish()
    }
}

impl WebhookRequest<'_> {
    pub const LARGEST_BODY: usize = 1024 * 1024;

    pub(crate) fn header(&self, name: &str) -> Result<Option<&str>, WebhookError> {
        let mut values = self
            .headers
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name));
        let first = values.next().map(|(_, value)| value.as_str());
        if values.next().is_some() {
            return Err(WebhookError::Malformed("a header is repeated"));
        }
        Ok(first)
    }

    pub(crate) fn required(&self, name: &str) -> Result<&str, WebhookError> {
        self.header(name)?
            .filter(|value| !value.is_empty())
            .ok_or(WebhookError::Malformed("a signature header is missing"))
    }

    pub(crate) fn check_size(&self) -> Result<(), WebhookError> {
        if self.body.is_empty() || self.body.len() > Self::LARGEST_BODY {
            return Err(WebhookError::Malformed("the body is empty or too large"));
        }
        Ok(())
    }
}

/// What a verified notice points to.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) enum Subject {
    /// Read this object from the gateway.
    Checkout(String),
    Payment(String),
    /// The notice itself says everything (Adyen).
    Facts(Box<Facts>),
    /// A report file is ready (Adyen).
    Report(String),
}

/// A webhook that passed verification. It holds only ids and amounts, so it
/// can be stored as JSON and processed after the gateway got its answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Notice {
    pub(crate) provider: Provider,
    pub(crate) mode: Mode,
    pub(crate) event_key: Option<String>,
    pub(crate) lookup: Lookup,
    pub(crate) subject: Subject,
    /// States to flag, whatever the gateway's API says afterwards.
    pub(crate) flags: Facts,
}

impl Notice {
    pub fn provider(&self) -> Provider {
        self.provider
    }

    /// Unique per event. `None` for Mollie, whose webhooks carry only an id.
    pub fn event_key(&self) -> Option<&str> {
        self.event_key.as_deref()
    }

    /// What the notice itself says about the order. It may be empty;
    /// [`PaymentGateway::resolve`] finds out more.
    pub fn lookup(&self) -> &Lookup {
        &self.lookup
    }

    /// The report that is ready, for notices that announce one. Read it with
    /// [`PaymentGateway::report`] instead of calling `resolve`.
    pub fn report(&self) -> Option<&str> {
        match &self.subject {
            Subject::Report(name) => Some(name),
            _ => None,
        }
    }
}

/// One payment gateway. See the crate documentation for the whole flow.
#[async_trait]
pub trait PaymentGateway: Send + Sync + fmt::Debug {
    fn provider(&self) -> Provider;

    fn mode(&self) -> Mode;

    /// Whether the gateway can take this amount. Use it to choose what to offer.
    fn supports(&self, amount: Money) -> bool {
        amount.to_wire_integer(self.provider()).is_ok()
    }

    /// Creates a checkout page. Safe to repeat with the same request.
    async fn create_checkout(&self, request: &CheckoutRequest) -> Result<Checkout, PaymentError>;

    /// Verifies a webhook the way this gateway documents it. The result is
    /// empty for events that have nothing to do with a payment. Answer those
    /// with 200 too.
    async fn verify_webhook(
        &self,
        request: WebhookRequest<'_>,
        now: SystemTime,
    ) -> Result<Vec<Notice>, WebhookError>;

    /// Turns a notice into an update, reading the gateway's current state
    /// where the notice is only a hint. `None` means the gateway does not know
    /// the payment, or it is not one of ours.
    async fn resolve(&self, notice: &Notice) -> Result<Option<Update>, PaymentError>;

    /// Reads the current state. For reconciliation, and for the return page.
    async fn refresh(&self, record: &PaymentRecord) -> Result<Update, PaymentError>;

    /// Collects an approved payment. Call it when
    /// [`PaymentRecord::needs_capture`] is true. Only PayPal needs it.
    async fn capture(&self, _record: &PaymentRecord) -> Result<Update, PaymentError> {
        Err(PaymentError::Unsupported)
    }

    /// Closes an unpaid checkout.
    async fn cancel_checkout(&self, record: &PaymentRecord) -> Result<Update, PaymentError>;

    /// Starts a refund. Apply the returned update at once; the final result
    /// comes later by webhook.
    async fn refund(
        &self,
        record: &PaymentRecord,
        request: &RefundRequest,
    ) -> Result<Update, PaymentError>;

    /// Downloads a report and turns its lines into updates. Only Adyen has
    /// reports that say more than `refresh`.
    async fn report(&self, _name: &str) -> Result<Vec<Update>, PaymentError> {
        Err(PaymentError::Unsupported)
    }

    /// The same for a report file that staff downloaded themselves.
    fn read_report(&self, _file: &[u8]) -> Result<Vec<Update>, PaymentError> {
        Err(PaymentError::Unsupported)
    }
}

pub(crate) fn seconds(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

pub(crate) fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

/// The same key for the same operation, also after a restart. It has the shape
/// of a UUID, because Adyen allows 64 characters and PayPal 38.
pub(crate) fn idempotency_key(provider: Provider, operation: &str, references: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in [provider.as_str(), operation].iter().chain(references) {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    let hex = hex::encode(&hash.finalize()[..16]);
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

impl CheckoutRequest {
    pub(crate) fn validate(&self, allow_http: bool) -> Result<(), PaymentError> {
        let length = self.description.chars().count();
        if !(1..=127).contains(&length) || self.description.chars().any(char::is_control) {
            return Err(PaymentError::InvalidRequest(
                "the description must have 1 to 127 characters",
            ));
        }
        for url in [&self.return_url, &self.cancel_url, &self.webhook_url] {
            let secure = url.scheme() == "https" || (allow_http && url.scheme() == "http");
            if !secure || !url.username().is_empty() || url.password().is_some() {
                return Err(PaymentError::InvalidRequest(
                    "return and webhook addresses must use https",
                ));
            }
        }
        Ok(())
    }
}

/// Parts shared by all gateways when they build an update.
pub(crate) fn update(
    record_provider: Provider,
    mode: Mode,
    lookup: Lookup,
    basis: Basis,
    facts: Facts,
) -> Update {
    Update {
        provider: record_provider,
        mode,
        lookup,
        event_key: None,
        basis,
        facts,
    }
}

/// Refuses a record that was made for another gateway or mode.
pub(crate) fn check_record(
    gateway: &dyn PaymentGateway,
    record: &PaymentRecord,
) -> Result<(), PaymentError> {
    if record.provider() != gateway.provider() || record.mode() != gateway.mode() {
        return Err(PaymentError::InvalidRequest(
            "the payment belongs to another gateway or mode",
        ));
    }
    Ok(())
}

pub(crate) fn checkout_of(record: &PaymentRecord) -> Result<&str, PaymentError> {
    record
        .checkout_id()
        .ok_or(PaymentError::NotAllowedNow("there is no checkout yet"))
}

/// The answer to a new refund, as an update.
pub(crate) fn refund_update(
    gateway: &dyn PaymentGateway,
    record: &PaymentRecord,
    request: &RefundRequest,
    refund_id: String,
    state: crate::RefundState,
) -> Update {
    let mut facts = Facts::default();
    facts.refunds.insert(
        refund_id,
        crate::Refund {
            amount: request.amount,
            state,
            reference: Some(request.reference.clone()),
        },
    );
    let lookup = Lookup {
        order: Some(record.order().clone()),
        checkout_id: record.checkout_id().map(str::to_owned),
        payment_id: record.payment_id().map(str::to_owned),
    };
    update(
        gateway.provider(),
        gateway.mode(),
        lookup,
        Basis::Event,
        facts,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_stable_distinct_and_short() {
        let key = |operation, references: &[&str]| {
            idempotency_key(Provider::PayPal, operation, references)
        };
        assert_eq!(key("refund", &["a", "b"]), key("refund", &["a", "b"]));
        assert_ne!(key("refund", &["a", "b"]), key("refund", &["ab", ""]));
        assert_ne!(key("refund", &["a"]), key("create", &["a"]));
        assert_eq!(key("refund", &["a"]).len(), 36);
    }

    #[test]
    fn references_cannot_smuggle_separators() {
        for bad in ["ab", "a:b", "a.b", "a/b", "a b", "ä-123", &"x".repeat(41)] {
            assert!(bad.parse::<OrderReference>().is_err(), "{bad}");
        }
        assert!("u12-0f8fad5bd9cb469fa16570867728950e"
            .parse::<OrderReference>()
            .is_ok());
    }

    #[test]
    fn debug_output_hides_checkout_addresses_and_webhook_contents() {
        let checkout = Checkout {
            checkout_id: "cs_1".into(),
            redirect_url: "https://checkout.stripe.com/c/pay/secret-part"
                .parse()
                .unwrap(),
        };
        assert!(!format!("{checkout:?}").contains("secret-part"));
        let headers = [("Authorization".to_owned(), "Basic abc".to_owned())];
        let request = WebhookRequest {
            headers: &headers,
            body: b"buyer@example.com",
        };
        let text = format!("{request:?}");
        assert!(!text.contains("abc") && !text.contains("buyer"));
    }
}
