//! Buying Dark Matter with money (PAY-001 to PAY-020).
//!
//! An order is stored with the server's own price before a gateway hears of
//! it. Everything a gateway says goes through [`flow`]: it is applied to the
//! order's record under a lock on the order's row, and the credit follows the
//! part of the price that is paid and still ours. So notices that arrive
//! twice, together, or in the wrong order end in the same balance.
//!
//! No connection to the database is held while a gateway is asked.

mod checkout;
mod flow;
mod gifts;
pub use gifts::PaymentDelivery;
mod notices;
mod staff;
mod work;

use std::fmt;

use adapter_provider_payments::{
    Gateways, Mode, Money, Off, PaymentError, PaymentRecord, PaymentStatus, Provider,
};
use serde_json::{json, Value};
use tokio_postgres::types::Json;
use tokio_postgres::Row;

use crate::gameplay::describe_db_error;
use crate::premium::PremiumShopError;
use crate::{Database, NotifyError};

pub use checkout::*;
pub use flow::*;
pub use notices::*;
pub use staff::*;
pub use work::*;

#[derive(Debug)]
pub enum PurchaseError {
    Invalid(&'static str),
    NotFound,
    /// Only accounts with a verified address buy (IDN-005).
    EmailUnverified,
    /// Refused because of the state of something. The code is for the client.
    Refused(&'static str),
    /// The gateway cannot be used at the moment, or refused.
    Gateway(PaymentError),
    Database(String),
}

impl fmt::Display for PurchaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(what) => write!(f, "invalid: {what}"),
            Self::NotFound => f.write_str("not found"),
            Self::EmailUnverified => f.write_str("the email address is not verified"),
            Self::Refused(code) => f.write_str(code),
            Self::Gateway(error) => error.fmt(f),
            Self::Database(error) => write!(f, "database error: {error}"),
        }
    }
}

impl std::error::Error for PurchaseError {}

impl From<tokio_postgres::Error> for PurchaseError {
    fn from(error: tokio_postgres::Error) -> Self {
        Self::Database(describe_db_error(&error))
    }
}

impl From<PaymentError> for PurchaseError {
    fn from(error: PaymentError) -> Self {
        Self::Gateway(error)
    }
}

impl From<NotifyError> for PurchaseError {
    fn from(error: NotifyError) -> Self {
        Self::Database(error.to_string())
    }
}

impl From<PremiumShopError> for PurchaseError {
    fn from(error: PremiumShopError) -> Self {
        match error {
            // Codes and sales refuse in the same words as in the shop.
            PremiumShopError::Conflict(code) => Self::Refused(code),
            PremiumShopError::EmailUnverified => Self::EmailUnverified,
            PremiumShopError::NotFound(_) => Self::NotFound,
            error => Self::Database(error.to_string()),
        }
    }
}

/// The conditions of live payments and what the buyer is shown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PaymentSettings {
    pub financial_retention_months: Option<i32>,
    pub seller_name: Option<String>,
    pub seller_address: Option<String>,
    pub seller_contact: Option<String>,
    pub seller_tax_id: Option<String>,
    pub allowed_countries: Option<Vec<String>>,
    pub minimum_age: Option<i32>,
    pub terms_version: Option<String>,
}

impl PaymentSettings {
    /// What is missing before real money may be taken (PAY-003).
    pub fn missing_for_live(&self) -> Vec<&'static str> {
        [
            (
                "financialRetentionMonths",
                self.financial_retention_months.is_some(),
            ),
            ("sellerName", self.seller_name.is_some()),
            ("sellerAddress", self.seller_address.is_some()),
            ("sellerContact", self.seller_contact.is_some()),
            (
                "allowedCountries",
                self.allowed_countries
                    .as_ref()
                    .is_some_and(|countries| !countries.is_empty()),
            ),
            ("minimumAge", self.minimum_age.is_some()),
            ("termsVersion", self.terms_version.is_some()),
        ]
        .into_iter()
        .filter_map(|(name, present)| (!present).then_some(name))
        .collect()
    }

    pub fn seller(&self) -> Value {
        json!({
            "name": self.seller_name,
            "address": self.seller_address,
            "contact": self.seller_contact,
            "taxId": self.seller_tax_id,
        })
    }

    pub(crate) fn read(row: &Row) -> Self {
        Self {
            financial_retention_months: row.get("financial_retention_months"),
            seller_name: row.get("seller_name"),
            seller_address: row.get("seller_address"),
            seller_contact: row.get("seller_contact"),
            seller_tax_id: row.get("seller_tax_id"),
            allowed_countries: row.get("allowed_countries"),
            minimum_age: row.get("minimum_age"),
            terms_version: row.get("terms_version"),
        }
    }
}

const SETTINGS: &str = "SELECT financial_retention_months, seller_name, seller_address,
        seller_contact, seller_tax_id, allowed_countries, minimum_age, terms_version
 FROM payment_settings";

/// Why a gateway is not offered, for staff.
pub fn gateway_problem(gateways: &Gateways, provider: Provider) -> Option<String> {
    gateways.get(provider).err().map(|off| match off {
        Off::NotConfigured => "not configured".to_string(),
        Off::Missing(names) => format!("missing: {}", names.join(", ")),
        Off::Unreadable(name) => format!("the file for {name} cannot be read"),
        Off::Invalid(why) => (*why).to_string(),
        Off::LiveNotEnabled => "PAYMENTS_LIVE_ENABLED is not true".to_string(),
    })
}

/// Only evidence captured with the original order, never today's seller settings.
/// A missing flag on a legacy order is not evidence that consent was given.
#[derive(Debug, Clone, PartialEq)]
pub struct PaymentAcceptance {
    pub accepted_terms: Option<bool>,
    pub terms_version: Option<String>,
    pub immediate_delivery: Option<bool>,
    pub accepted_at: Option<i64>,
}

impl PaymentAcceptance {
    fn read(row: &Row) -> Self {
        let terms: Value = row.get("checkout_terms");
        let accepted_terms = terms["accepted"].as_bool();
        let immediate_delivery = terms["immediateDelivery"].as_bool();
        Self {
            accepted_terms,
            terms_version: terms["version"].as_str().map(str::to_owned),
            immediate_delivery,
            accepted_at: (accepted_terms == Some(true) && immediate_delivery == Some(true))
                .then(|| row.get("placed_at")),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PaymentOrderRow {
    pub acceptance: PaymentAcceptance,
    pub id: i64,
    pub reference: String,
    pub universe_id: i64,
    pub user_id: i32,
    pub pack: String,
    pub dark_matter: i32,
    pub amount_minor: i64,
    pub currency: String,
    pub provider: String,
    pub is_live: bool,
    /// See `adapter_provider_payments::PaymentStatus`.
    pub status: String,
    /// none, waiting, approved or refused.
    pub review: String,
    pub credited: i32,
    pub gift_to: Option<String>,
    pub gift_code: bool,
    pub gift_expires_at: Option<i64>,
    pub gift_direct: bool,
    pub gift_redeemed: bool,
    pub attention: Value,
    pub created_at_unix: i64,
    pub paid_at_unix: Option<i64>,
}

const ORDER_COLUMNS: &str = "id, reference, universe_id, user_id, pack_code, dark_matter,
    amount_minor, currency::TEXT AS currency, provider, mode, status, review, credited, attention,
    terms AS checkout_terms, unix_seconds(created_at) AS placed_at,
    COALESCE(terms->>'giftMode'='direct',false) AS gift_direct,
    (SELECT u.username FROM payment_gifts g JOIN users u ON u.id=g.recipient_id
      WHERE g.order_id=payment_orders.id AND g.mode='direct' AND u.privacy_erased_at IS NULL) AS gift_to,
    (SELECT EXTRACT(EPOCH FROM g.code_expires_at)::BIGINT FROM payment_gifts g
       WHERE g.order_id=payment_orders.id AND g.code_hash IS NOT NULL) AS gift_expires_at,
    EXISTS(SELECT FROM payment_gifts g WHERE g.order_id=payment_orders.id AND g.mode='code') AS gift_code,
    EXISTS(SELECT FROM payment_gifts g WHERE g.order_id=payment_orders.id AND g.redeemed_at IS NOT NULL) AS gift_redeemed,
    EXTRACT(EPOCH FROM created_at)::BIGINT AS created_unix,
    EXTRACT(EPOCH FROM paid_at)::BIGINT AS paid_unix";

impl PaymentOrderRow {
    pub(crate) fn read(row: &Row) -> Self {
        Self {
            acceptance: PaymentAcceptance::read(row),
            id: row.get("id"),
            reference: row.get("reference"),
            universe_id: row.get("universe_id"),
            user_id: row.get("user_id"),
            pack: row.get("pack_code"),
            dark_matter: row.get("dark_matter"),
            amount_minor: row.get("amount_minor"),
            currency: row.get("currency"),
            provider: row.get("provider"),
            is_live: row.get::<_, String>("mode") == "live",
            status: row.get("status"),
            review: row.get("review"),
            credited: row.get("credited"),
            gift_to: row.get("gift_to"),
            gift_code: row.get("gift_code"),
            gift_expires_at: row.get("gift_expires_at"),
            gift_direct: row.get("gift_direct"),
            gift_redeemed: row.get("gift_redeemed"),
            attention: row.get("attention"),
            created_at_unix: row.get("created_unix"),
            paid_at_unix: row.get("paid_unix"),
        }
    }
}

fn mode_key(mode: Mode) -> &'static str {
    match mode {
        Mode::Test => "test",
        Mode::Live => "live",
    }
}

fn parse_provider(name: &str) -> Result<Provider, PurchaseError> {
    name.parse()
        .map_err(|_| PurchaseError::Database(format!("unknown payment provider: {name}")))
}

fn read_record(row: &Row) -> Result<PaymentRecord, PurchaseError> {
    row.try_get::<_, Json<PaymentRecord>>("record")
        .map(|record| record.0)
        .map_err(PurchaseError::from)
}

/// The record together with the stored `status` and `can_be_paid`. Orders that
/// staff refused, or that were given up before this was written into the
/// record, are cancelled there too, so that no notice opens them again.
fn read_order_record(row: &Row) -> Result<PaymentRecord, PurchaseError> {
    let mut record = read_record(row)?;
    let is_open = matches!(
        record.status(),
        PaymentStatus::Created | PaymentStatus::Pending | PaymentStatus::Failed
    );
    if is_open && row.try_get::<_, &str>("status")? == PaymentStatus::Cancelled.as_str() {
        record.mark_cancelled(row.try_get("can_be_paid")?);
    }
    Ok(record)
}

/// For people: `9.99`, or `500` for a currency without a minor unit.
pub fn decimal_amount(amount: Money) -> String {
    let decimals = amount.currency().decimals();
    if decimals == 0 {
        return amount.minor().to_string();
    }
    let unit = 10_i64.pow(decimals);
    format!(
        "{}.{:0width$}",
        amount.minor() / unit,
        amount.minor() % unit,
        width = decimals as usize
    )
}

impl Database {
    async fn payment_client(&self) -> Result<deadpool_postgres::Client, PurchaseError> {
        self.pool
            .get()
            .await
            .map_err(|error| PurchaseError::Database(error.to_string()))
    }

    pub async fn payment_settings(&self) -> Result<PaymentSettings, PurchaseError> {
        Ok(self
            .payment_client()
            .await?
            .query_opt(SETTINGS, &[])
            .await?
            .as_ref()
            .map(PaymentSettings::read)
            .unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_payments_need_every_condition() {
        let mut settings = PaymentSettings {
            financial_retention_months: None,
            seller_name: Some("Shop".into()),
            seller_address: Some("Street 1".into()),
            seller_contact: Some("shop@example.com".into()),
            seller_tax_id: None,
            allowed_countries: Some(vec!["PT".into()]),
            minimum_age: Some(18),
            terms_version: Some("1".into()),
        };
        assert_eq!(settings.missing_for_live(), ["financialRetentionMonths"]);
        settings.financial_retention_months = Some(120);
        assert!(settings.missing_for_live().is_empty());
        settings.allowed_countries = Some(vec![]);
        assert_eq!(settings.missing_for_live(), ["allowedCountries"]);
        assert_eq!(PaymentSettings::default().missing_for_live().len(), 7);
    }

    #[test]
    fn amounts_for_people() {
        for (minor, currency, text) in [
            (299, "USD", "2.99"),
            (5, "EUR", "0.05"),
            (500, "JPY", "500"),
            (1234, "KWD", "1.234"),
        ] {
            let amount = Money::new(minor, currency.parse().unwrap()).unwrap();
            assert_eq!(decimal_amount(amount), text);
        }
    }
}
