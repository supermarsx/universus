//! Payments through Stripe, PayPal, Adyen and Mollie behind one interface.
//!
//! The buyer always pays on the gateway's own page, so card data never reaches
//! this server. This crate talks to the gateways, verifies their webhooks and
//! works out one [`PaymentStatus`]. It stores nothing and credits nothing:
//! that belongs to the caller.
//!
//! # The flow
//!
//! 1. Create the order in the database with the server's own price, and with it
//!    a [`PaymentRecord`]. Commit.
//! 2. [`PaymentGateway::create_checkout`], then store the id with
//!    [`PaymentRecord::attach_checkout`], then redirect the buyer.
//! 3. For every webhook call [`PaymentGateway::verify_webhook`] with the raw
//!    body. Store the notices, answer 200, and process them afterwards.
//!    Gateways give up after 10 to 15 seconds and send again.
//! 4. For every notice call [`PaymentGateway::resolve`]. Find the order by
//!    [`Update::lookup`], lock its row, [`PaymentRecord::apply`] the update,
//!    correct the credit to match [`PaymentRecord::retained`], and commit all
//!    of that together.
//! 5. If [`PaymentRecord::needs_capture`] is true, call
//!    [`PaymentGateway::capture`] and apply its update the same way.
//!
//! ```no_run
//! use std::time::SystemTime;
//! use adapter_provider_payments::*;
//!
//! # struct Row { record: PaymentRecord }
//! # async fn lock_order(_: Provider, _: &Lookup) -> Option<Row> { None }
//! # async fn set_credit_and_commit(_: Row, _: Money) {}
//! # async fn example(return_url: url::Url, headers: Vec<(String, String)>, body: Vec<u8>)
//! # -> Result<(), Box<dyn std::error::Error>> {
//! let gateways = Gateways::from_settings(
//!     environment_setting,
//!     &platform_auth::runtime_environment(),
//! );
//! let gateway = gateways.get(Provider::Stripe).map_err(|off| format!("{off:?}"))?;
//!
//! // Checkout. The universe is part of the reference, so a notice finds its shard.
//! let order: OrderReference = "u12-0f8fad5bd9cb469fa16570867728950e".parse()?;
//! let price = Money::new(299, "USD".parse()?)?;
//! let mut record = PaymentRecord::new(gateway.provider(), gateway.mode(), order.clone(), price);
//! let checkout = gateway
//!     .create_checkout(&CheckoutRequest {
//!         order,
//!         amount: price,
//!         description: "500 Dark Matter".into(),
//!         return_url: return_url.clone(),
//!         cancel_url: return_url.clone(),
//!         webhook_url: return_url,
//!         locale: Locale::EnUs,
//!         expires_at: None,
//!     })
//!     .await?;
//! record.attach_checkout(&checkout.checkout_id);
//! // Store the record, then redirect to checkout.redirect_url.
//!
//! // Webhook. An error's `http_status()` is the answer to give.
//! let request = WebhookRequest { headers: &headers, body: &body };
//! for notice in gateway.verify_webhook(request, SystemTime::now()).await? {
//!     let Some(update) = gateway.resolve(&notice).await? else { continue };
//!     let Some(mut row) = lock_order(update.provider(), update.lookup()).await else { continue };
//!     if let Outcome::Changed { .. } = row.record.apply(&update)? {
//!         let paid_part = row.record.retained();
//!         set_credit_and_commit(row, paid_part).await;
//!     }
//! }
//! # Ok(())
//! # }
//! ```
//!
//! # Rules for callers
//!
//! - Credit from [`PaymentRecord::retained`], never from a status alone and
//!   never because the browser came back. It falls after a refund or dispute
//!   and rises again when a dispute is won or a refund fails.
//! - Match an update by `lookup().order`. Notices about refunds made in a
//!   gateway's dashboard may lack it; then use the payment id, which is
//!   [`PaymentRecord::payment_id`].
//! - Show [`PaymentRecord::attention`] to staff.
//! - Mollie's webhook is not signed. Look its id up in your orders before you
//!   call `resolve`, and limit the rate of the route.
//! - After [`PaymentError::Unavailable`] with `outcome_unknown`, repeat the same
//!   call within [`Provider::idempotency_window`]. Later, refresh first.
//! - PayPal forgets orders that were never approved and answers
//!   [`PaymentError::NotFound`]. Then call [`PaymentRecord::mark_expired`].
//! - Adyen reports refunds and disputes only by webhook, so `refresh` cannot
//!   find a lost one. [`PaymentGateway::report`] reads Adyen's daily report for
//!   those; a notice with [`Notice::report`] says that one is ready.
//!
//! # Settings
//!
//! | Setting | Meaning |
//! | --- | --- |
//! | `PAYMENTS_LIVE_ENABLED` | `true` allows live credentials |
//! | `STRIPE_SECRET_KEY` | `sk_` or restricted `rk_` key; its prefix sets the mode |
//! | `STRIPE_WEBHOOK_SECRETS` | `whsec_...`, or `new,old` while rolling |
//! | `STRIPE_FUNDING_WEBHOOK_SECRET` | Separate subscription and donation endpoint, or `new,old` while rolling |
//! | `STRIPE_CHECKOUT_DOMAIN` | optional custom checkout domain |
//! | `PAYPAL_CLIENT_ID`, `PAYPAL_CLIENT_SECRET` | REST app |
//! | `PAYPAL_WEBHOOK_IDS` | webhook id, or two |
//! | `PAYPAL_MODE`, `ADYEN_MODE` | `test` (default) or `live` |
//! | `ADYEN_API_KEY`, `ADYEN_MERCHANT_ACCOUNT` | Checkout API credential |
//! | `ADYEN_HMAC_KEYS` | HMAC key in hexadecimal, or two |
//! | `ADYEN_WEBHOOK_USERNAME`, `ADYEN_WEBHOOK_PASSWORD` | optional, recommended |
//! | `ADYEN_REPORT_API_KEY` | optional, recommended: key of the report user, for finding lost notices |
//! | `ADYEN_LIVE_URL_PREFIX` | needed in live mode |
//! | `MOLLIE_API_KEY` | `test_` or `live_` key; its prefix sets the mode |
//! | `*_TEST_BASE_URL` | a local fake; refused in production |
//!
//! Each can also be given as `NAME_FILE`.

#![forbid(unsafe_code)]

mod adyen;
mod adyen_report;
mod catalog;
mod config;
mod date;
mod error;
mod gateway;
mod http;
mod json;
mod mollie;
mod money;
mod paypal;
mod record;
mod secret;
mod stripe;

#[cfg(feature = "fakes")]
pub mod fake;

pub use adyen::AdyenGateway;
pub use catalog::{active_products, default_product_catalog, find_product, Product};
pub use config::{environment_setting, Gateways, Off};
pub use error::{PaymentError, WebhookError};
pub use gateway::{
    Checkout, CheckoutRequest, Locale, Mode, Notice, OrderReference, PaymentGateway, Provider,
    RefundReference, RefundRequest, WebhookRequest,
};
pub use mollie::MollieGateway;
pub use money::{Currency, Money};
pub use paypal::PayPalGateway;
pub use record::{
    Attention, Dispute, DisputeState, Lookup, Outcome, PaymentRecord, PaymentStatus, Refund,
    RefundState, Update, WrongPayment,
};
pub use secret::Secret;
pub use stripe::{FundingHint, FundingState, StripeGateway};

/// The last step of `resolve` for gateways whose state was read by API.
fn finish_resolve(
    gateway: &dyn PaymentGateway,
    notice: &Notice,
    found: Result<Option<Update>, PaymentError>,
) -> Result<Option<Update>, PaymentError> {
    if notice.provider != gateway.provider() || notice.mode != gateway.mode() {
        return Err(PaymentError::InvalidRequest(
            "the notice belongs to another gateway or mode",
        ));
    }
    let update = match found {
        Err(PaymentError::NotFound(_)) => None,
        result => result?,
    };
    // Without our reference the payment was not made by this crate.
    Ok(update
        .filter(|update| update.lookup.order.is_some())
        .map(|mut update| {
            update.event_key.clone_from(&notice.event_key);
            update
                .facts
                .unknown
                .extend(notice.flags.unknown.iter().cloned());
            update
        }))
}
