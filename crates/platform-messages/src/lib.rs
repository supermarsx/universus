#![forbid(unsafe_code)]
//! Emails and SMS: their words, and the service loop that sends them.
//!
//! The words are in `crates/app-web-frontend/locales/<language>/mail.json`,
//! beside the texts of the site. A text missing in a language is taken from
//! en-US.

mod catalogue;
mod dispatcher;
mod email;
mod service;
mod signatures;
mod sms;
mod tokens;

pub use catalogue::{language, Texts, LANGUAGES};
pub use dispatcher::{
    retry_delay_seconds, Authority, Carrier, ChannelReport, Dispatcher, DispatcherSettings,
    FailureKind, SendFailure,
};
pub use email::{write_email, write_unsubscribe_page, EmailText, UnsubscribePage};
pub use service::{
    dispatchers, number, run_dispatchers, secret, serve_while_sending, setting, token_authority,
    Health, ShardDispatchers,
};
pub use signatures::{form_signature_is_valid, report_signature_is_valid};
pub use sms::{sms_parts, write_sms};
pub use tokens::{
    phone_code, unsubscribe_message, unsubscribe_token, LOCAL_PHONE_CODE_KEY, PHONE_CODE_KEY_ENV,
};

/// A message that cannot be written, as a reason code for the outbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unwritable(pub &'static str);
