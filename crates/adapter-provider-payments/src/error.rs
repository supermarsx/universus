use std::fmt;

use crate::Provider;

/// What went wrong with a call to a gateway or with a request to make one.
///
/// Errors never carry a secret, a personal detail, a URL or the text of a
/// gateway's answer. At most they carry the gateway's short machine code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaymentError {
    /// The caller's request cannot be sent. Nothing was sent.
    InvalidRequest(&'static str),
    /// This gateway cannot take payments in this currency.
    UnsupportedCurrency,
    /// This gateway has no such operation.
    Unsupported,
    /// The payment is not in a state that allows the operation.
    NotAllowedNow(&'static str),
    /// The refund is larger than what is left of the payment.
    RefundExceedsPayment,
    /// The payment was confirmed, but the gateway's own payment id has not
    /// arrived yet (Adyen sends it only in the webhook).
    PaymentReferenceUnknown,
    /// The gateway does not know the id.
    NotFound(Provider),
    /// The gateway refused our credentials.
    CredentialsRejected(Provider),
    /// The gateway understood the request and refused it.
    Rejected {
        provider: Provider,
        status: u16,
        code: Option<String>,
    },
    /// The gateway could not be reached, was overloaded or failed.
    ///
    /// With `outcome_unknown` the operation may have happened. Repeat it only
    /// with the same references and inside [`Provider::idempotency_window`],
    /// or refresh the payment first.
    Unavailable {
        provider: Provider,
        outcome_unknown: bool,
    },
    /// The gateway's answer does not match its documentation or our request.
    UnexpectedResponse {
        provider: Provider,
        what: &'static str,
    },
}

impl fmt::Display for PaymentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRequest(what) => write!(f, "invalid payment request: {what}"),
            Self::UnsupportedCurrency => write!(f, "the gateway does not support this currency"),
            Self::Unsupported => write!(f, "the gateway does not support this operation"),
            Self::NotAllowedNow(why) => write!(f, "not possible now: {why}"),
            Self::RefundExceedsPayment => write!(f, "the refund exceeds what is left to refund"),
            Self::PaymentReferenceUnknown => {
                write!(f, "the gateway's payment reference is not known yet")
            }
            Self::NotFound(provider) => write!(f, "{provider} does not know this payment"),
            Self::CredentialsRejected(provider) => write!(f, "{provider} refused our credentials"),
            Self::Rejected {
                provider,
                status,
                code,
            } => write!(
                f,
                "{provider} refused the request (HTTP {status}, code {})",
                code.as_deref().unwrap_or("none")
            ),
            Self::Unavailable {
                provider,
                outcome_unknown,
            } => write!(
                f,
                "{provider} is unavailable{}",
                if *outcome_unknown {
                    ", and the operation may have happened"
                } else {
                    ""
                }
            ),
            Self::UnexpectedResponse { provider, what } => {
                write!(f, "unexpected answer from {provider}: {what}")
            }
        }
    }
}

impl std::error::Error for PaymentError {}

/// Why a webhook was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebhookError {
    /// Something the gateway always sends is missing or malformed.
    Malformed(&'static str),
    /// The signature, key or account does not match.
    NotAuthentic,
    /// The signature is good but too old, or from the future.
    OutsideTolerance,
    /// The notice belongs to the other of test and live.
    WrongMode,
    /// The notice could not be checked now. The gateway should send it again.
    CannotVerifyNow(PaymentError),
}

impl WebhookError {
    /// The HTTP status to answer with.
    pub fn http_status(&self) -> u16 {
        match self {
            Self::CannotVerifyNow(_) => 503,
            Self::NotAuthentic => 401,
            _ => 400,
        }
    }
}

impl fmt::Display for WebhookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(what) => write!(f, "malformed webhook: {what}"),
            Self::NotAuthentic => write!(f, "the webhook is not authentic"),
            Self::OutsideTolerance => write!(f, "the webhook's time is outside the tolerance"),
            Self::WrongMode => write!(f, "the webhook mixes test and live mode"),
            Self::CannotVerifyNow(cause) => {
                write!(f, "the webhook cannot be verified now: {cause}")
            }
        }
    }
}

impl std::error::Error for WebhookError {}
