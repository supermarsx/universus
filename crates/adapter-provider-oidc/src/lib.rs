#![forbid(unsafe_code)]
//! Sign-in through other sites: OpenID Connect with discovery, and the OAuth of
//! Discord and GitHub, always as authorization code with PKCE.
//!
//! This crate speaks to the provider and says who signed in there. What that
//! person may do here is decided elsewhere. Nothing in here logs, and no error
//! contains an address, a code, a token or an answer of the provider.

mod captcha;
mod config;
#[cfg(feature = "fake")]
pub mod fake;
mod http;
mod provider;
mod token;

pub use captcha::*;
pub use config::*;
pub use provider::*;

/// Why a provider could not say who somebody is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    /// It cannot be reached or does not work. Trying again later may help.
    Unavailable(&'static str),
    /// Its answer is not acceptable. The text is a fixed name, for logs.
    Refused(&'static str),
}

impl std::fmt::Display for ProviderError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(reason) => write!(formatter, "provider unavailable: {reason}"),
            Self::Refused(reason) => write!(formatter, "provider answer refused: {reason}"),
        }
    }
}

impl std::error::Error for ProviderError {}
