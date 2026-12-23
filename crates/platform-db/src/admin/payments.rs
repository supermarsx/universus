//! What staff can do in the shop: refunds, reviews and settings (PAY-015,
//! PAY-016, PRM-007).

use std::collections::BTreeMap;

use adapter_provider_payments::{Currency, Money};
use platform_auth::Permission;
use serde_json::{json, Value};
use tokio_postgres::types::Json;
use tokio_postgres::GenericClient;

use super::grants::set_price;
use super::{Done, Work};
use crate::payments::refund_room;
use crate::premium::tell;
use crate::{PaymentLimit, PaymentPack, PaymentSettings, StaffError, StaffTarget};

const LARGEST_PRICE: i32 = 1_000_000;

#[derive(Debug, Clone, PartialEq)]
pub enum PaymentChange {
    /// Gives money back. The gateway is asked after this is stored.
    Refund {
        order_id: i64,
        amount_minor: i64,
    },
    /// An order above the limit may be paid, or not.
    Review {
        order_id: i64,
        approve: bool,
    },
    ResolveDifference {
        difference_id: i64,
    },
    /// Replaces them all.
    Settings(PaymentSettings),
    /// Creates or replaces a pack with its prices.
    Pack(PaymentPack),
    /// Creates or replaces the limits of a currency.
    Limit(PaymentLimit),
    /// `None` keeps a value. Purchases made before keep what they bought.
    PremiumItem {
        code: String,
        price: Option<i32>,
        duration_hours: Option<i32>,
        effects: Option<BTreeMap<String, f64>>,
        active: Option<bool>,
    },
}

impl PaymentChange {
    pub(super) const fn name(&self) -> &'static str {
        match self {
            Self::Refund { .. } => "payment.refund",
            Self::Review { .. } => "payment.review",
            Self::ResolveDifference { .. } => "payment.resolve_difference",
            Self::Settings(_) => "payment.settings",
            Self::Pack(_) => "payment.pack",
            Self::Limit(_) => "payment.limit",
            Self::PremiumItem { .. } => "shop.item",
        }
    }

    pub(super) const fn permission(&self) -> Permission {
        match self {
            Self::Refund { .. } | Self::Review { .. } => Permission::PaymentsRefund,
            Self::ResolveDifference { .. } => Permission::PaymentsReconcile,
            Self::Settings(_) => Permission::PaymentsRetention,
            // Real money is a matter of finance, not of the game.
            Self::Pack(_) | Self::Limit(_) => Permission::PaymentsPrices,
            Self::PremiumItem { .. } => Permission::GameConfig,
        }
    }

    pub(super) const fn is_destructive(&self) -> bool {
        !matches!(self, Self::ResolveDifference { .. })
    }

    pub(super) async fn target(
        &self,
        client: &(impl GenericClient + Sync),
    ) -> Result<StaffTarget, StaffError> {
        match self {
            Self::Refund { order_id, .. } | Self::Review { order_id, .. } => {
                let row = client
                    .query_opt(
                        "SELECT player.universe_id, player.id AS owner_id
                         FROM payment_orders AS ordered JOIN users AS player
                           ON player.id = ordered.user_id
                         WHERE ordered.id = $1",
                        &[order_id],
                    )
                    .await?
                    .ok_or(StaffError::NotFound)?;
                Ok(StaffTarget::in_universe(
                    row.get("universe_id"),
                    "payment_order",
                    order_id,
                    row.get("owner_id"),
                ))
            }
            Self::ResolveDifference { difference_id } => {
                Ok(StaffTarget::platform("payment_difference", difference_id))
            }
            Self::Settings(_) => Ok(StaffTarget::platform("payment_settings", "")),
            Self::Pack(pack) => Ok(StaffTarget::platform("payment_pack", &pack.code)),
            Self::Limit(limit) => Ok(StaffTarget::platform("payment_limit", &limit.currency)),
            Self::PremiumItem { code, .. } => Ok(StaffTarget::platform("premium_item", code)),
        }
    }

    pub(super) async fn apply(&self, work: &Work<'_>) -> Result<Done, StaffError> {
        match self {
            Self::Refund {
                order_id,
                amount_minor,
            } => refund(work, *order_id, *amount_minor).await,
            Self::Review { order_id, approve } => review(work, *order_id, *approve).await,
            Self::ResolveDifference { difference_id } => resolve(work, *difference_id).await,
            Self::Settings(settings) => save_settings(work, settings).await,
            Self::Pack(pack) => save_pack(work, pack).await,
            Self::Limit(limit) => save_limit(work, limit).await,
            Self::PremiumItem {
                code,
                price,
                duration_hours,
                effects,
                active,
            } => {
                save_item(
                    work,
                    code,
                    *price,
                    *duration_hours,
                    effects.as_ref(),
                    *active,
                )
                .await
            }
        }
    }
}

async fn refund(work: &Work<'_>, order_id: i64, amount_minor: i64) -> Result<Done, StaffError> {
    // Refunds of one order follow one another, and are counted only after the
    // lock is there.
    work.transaction
        .query_opt(
            "SELECT id FROM payment_orders WHERE id = $1 FOR UPDATE",
            &[&order_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    let order = refund_room(&**work.transaction, order_id, None)
        .await
        .map_err(|error| StaffError::Database(error.to_string()))?
        .ok_or(StaffError::NotFound)?;
    let left = order.left;
    if amount_minor <= 0 {
        return Err(StaffError::Invalid("amount"));
    }
    if amount_minor > left {
        return Err(StaffError::Conflict("more_than_paid"));
    }
    let refund: i64 = work
        .transaction
        .query_one(
            "INSERT INTO payment_refunds
                (order_id, amount_minor, reason, staff_id, next_attempt_at)
             VALUES ($1, $2, LEFT($3, 500), $4, now() + INTERVAL '1 minute') RETURNING id",
            &[&order_id, &amount_minor, &work.reason, &work.staff_id],
        )
        .await?
        .get("id");
    Ok(Done::new(
        json!({ "status": order.status, "refundable": left }),
        json!({ "refundId": refund, "orderId": order_id, "amount": amount_minor,
                "refundable": left - amount_minor }),
    ))
}

async fn review(work: &Work<'_>, order_id: i64, approve: bool) -> Result<Done, StaffError> {
    let row = work
        .transaction
        .query_opt(
            "UPDATE payment_orders
             SET review = CASE WHEN $2 THEN 'approved' ELSE 'refused' END, reviewed_by = $3,
                 status = CASE WHEN $2 THEN status ELSE 'cancelled' END,
                 can_be_paid = can_be_paid AND $2,
                 next_check_at = CASE WHEN $2 THEN now() + INTERVAL '7 days' END,
                 updated_at = now()
             WHERE id = $1 AND review = 'waiting' RETURNING user_id",
            &[&order_id, &approve, &work.staff_id],
        )
        .await?
        .ok_or(StaffError::Conflict("not_waiting"))?;
    let decision = if approve { "approved" } else { "refused" };
    tell(
        work.transaction,
        row.get("user_id"),
        json!({ "event": "order_reviewed", "orderId": order_id, "decision": decision }),
    )
    .await
    .map_err(|error| StaffError::Database(error.to_string()))?;
    Ok(Done::new(
        json!({ "review": "waiting" }),
        json!({ "orderId": order_id, "review": decision }),
    ))
}

async fn resolve(work: &Work<'_>, difference_id: i64) -> Result<Done, StaffError> {
    let resolved = work
        .transaction
        .execute(
            "UPDATE payment_differences
             SET resolved_at = now(), resolved_by = $2, resolution = LEFT($3, 500)
             WHERE id = $1 AND resolved_at IS NULL",
            &[&difference_id, &work.staff_id, &work.reason],
        )
        .await?;
    if resolved == 0 {
        return Err(StaffError::Conflict("not_open"));
    }
    Ok(Done::new(
        json!({ "resolved": false }),
        json!({ "differenceId": difference_id, "resolved": true }),
    ))
}

fn settings_json(settings: &PaymentSettings) -> Value {
    json!({
        "financialRetentionMonths": settings.financial_retention_months,
        "seller": settings.seller(),
        "allowedCountries": settings.allowed_countries,
        "minimumAge": settings.minimum_age,
        "termsVersion": settings.terms_version,
        "missingForLive": settings.missing_for_live(),
    })
}

async fn save_settings(work: &Work<'_>, new: &PaymentSettings) -> Result<Done, StaffError> {
    let text = |value: &Option<String>, longest: usize| {
        value
            .as_ref()
            .is_none_or(|value| (1..=longest).contains(&value.trim().chars().count()))
    };
    let is_country =
        |code: &String| code.len() == 2 && code.bytes().all(|byte| byte.is_ascii_uppercase());
    for (is_valid, name) in [
        (text(&new.seller_name, 200), "sellerName"),
        (text(&new.seller_address, 500), "sellerAddress"),
        (text(&new.seller_contact, 200), "sellerContact"),
        (text(&new.seller_tax_id, 60), "sellerTaxId"),
        (text(&new.terms_version, 40), "termsVersion"),
        (
            new.financial_retention_months
                .is_none_or(|months| (1..=240).contains(&months)),
            "financialRetentionMonths",
        ),
        (
            new.minimum_age.is_none_or(|age| (13..=21).contains(&age)),
            "minimumAge",
        ),
        (
            new.allowed_countries
                .as_ref()
                .is_none_or(|codes| codes.iter().all(is_country)),
            "allowedCountries",
        ),
    ] {
        if !is_valid {
            return Err(StaffError::Invalid(name));
        }
    }
    let before = work
        .transaction
        .query_opt(
            "SELECT financial_retention_months, seller_name, seller_address, seller_contact,
                    seller_tax_id, allowed_countries, minimum_age, terms_version
             FROM payment_settings FOR UPDATE",
            &[],
        )
        .await?
        .as_ref()
        .map(PaymentSettings::read)
        .unwrap_or_default();
    // Once orders depend on it, the retention can change but not disappear.
    if before.financial_retention_months.is_some() && new.financial_retention_months.is_none() {
        return Err(StaffError::Conflict("retention_required"));
    }
    work.transaction
        .execute(
            "INSERT INTO payment_settings
                (id, financial_retention_months, seller_name, seller_address, seller_contact,
                 seller_tax_id, allowed_countries, minimum_age, terms_version, updated_by)
             VALUES (TRUE, $1, $2, $3, $4, $5, $6, $7, $8, $9)
             ON CONFLICT (id) DO UPDATE SET
                 financial_retention_months = EXCLUDED.financial_retention_months,
                 seller_name = EXCLUDED.seller_name, seller_address = EXCLUDED.seller_address,
                 seller_contact = EXCLUDED.seller_contact, seller_tax_id = EXCLUDED.seller_tax_id,
                 allowed_countries = EXCLUDED.allowed_countries,
                 minimum_age = EXCLUDED.minimum_age, terms_version = EXCLUDED.terms_version,
                 updated_by = EXCLUDED.updated_by, updated_at = now()",
            &[
                &new.financial_retention_months,
                &new.seller_name,
                &new.seller_address,
                &new.seller_contact,
                &new.seller_tax_id,
                &new.allowed_countries,
                &new.minimum_age,
                &new.terms_version,
                &work.staff_id,
            ],
        )
        .await?;
    Ok(Done::new(settings_json(&before), settings_json(new)))
}

async fn save_pack(work: &Work<'_>, pack: &PaymentPack) -> Result<Done, StaffError> {
    let is_code = (1..=40).contains(&pack.code.len())
        && pack
            .code
            .starts_with(|first: char| first.is_ascii_lowercase())
        && pack.code.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        });
    if !is_code {
        return Err(StaffError::Invalid("code"));
    }
    if !(1..=1_000_000).contains(&pack.dark_matter) {
        return Err(StaffError::Invalid("darkMatter"));
    }
    for (currency, amount) in &pack.prices {
        check_amount(currency, *amount)?;
    }
    let before = work
        .transaction
        .query_opt(
            "SELECT jsonb_build_object(
                        'darkMatter', pack.dark_matter, 'active', pack.active, 'prices', COALESCE(
                            (SELECT jsonb_object_agg(price.currency, price.amount_minor)
                             FROM payment_pack_prices AS price WHERE price.pack_code = pack.code),
                            '{}')) AS before
             FROM payment_packs AS pack WHERE pack.code = $1 FOR UPDATE",
            &[&pack.code],
        )
        .await?
        .map_or(Value::Null, |row| row.get("before"));
    work.transaction
        .execute(
            "INSERT INTO payment_packs (code, dark_matter, active, position)
             VALUES ($1, $2, $3, (SELECT COALESCE(MAX(position), 0) + 1 FROM payment_packs))
             ON CONFLICT (code) DO UPDATE SET dark_matter = EXCLUDED.dark_matter,
                 active = EXCLUDED.active, updated_at = now()",
            &[&pack.code, &pack.dark_matter, &pack.active],
        )
        .await?;
    work.transaction
        .execute(
            "DELETE FROM payment_pack_prices WHERE pack_code = $1",
            &[&pack.code],
        )
        .await?;
    let mut prices = json!({});
    for (currency, amount) in &pack.prices {
        prices[currency] = (*amount).into();
        work.transaction
            .execute(
                "INSERT INTO payment_pack_prices (pack_code, currency, amount_minor)
                 VALUES ($1, $2::TEXT, $3)
                 ON CONFLICT (pack_code, currency) DO UPDATE
                 SET amount_minor = EXCLUDED.amount_minor",
                &[&pack.code, currency, amount],
            )
            .await?;
    }
    let is_better = before.is_null()
        || i64::from(pack.dark_matter) > before["darkMatter"].as_i64().unwrap_or(0)
        || (pack.active && before["active"] == false)
        || pack.prices.iter().any(|(currency, amount)| {
            before["prices"][currency]
                .as_i64()
                .is_none_or(|old| *amount < old)
        });
    if is_better {
        set_price(work, "pack", &pack.code).await?;
    }
    Ok(Done::new(
        before,
        json!({ "darkMatter": pack.dark_matter, "active": pack.active, "prices": prices }),
    ))
}

fn check_amount(currency: &str, amount: i64) -> Result<(), StaffError> {
    let currency: Currency = currency
        .parse()
        .map_err(|_| StaffError::Invalid("currency"))?;
    Money::new(amount, currency)
        .ok()
        .filter(|amount| amount.minor() <= 99_999_999)
        .map(|_| ())
        .ok_or(StaffError::Invalid("amount"))
}

async fn save_limit(work: &Work<'_>, limit: &PaymentLimit) -> Result<Done, StaffError> {
    for amount in [
        limit.daily_minor,
        limit.monthly_minor,
        limit.review_above_minor,
    ] {
        check_amount(&limit.currency, amount)?;
    }
    if limit.monthly_minor < limit.daily_minor {
        return Err(StaffError::Invalid("monthly"));
    }
    let as_json = |daily: i64, monthly: i64, review: i64| {
        json!({ "currency": limit.currency, "daily": daily, "monthly": monthly,
                "reviewAbove": review })
    };
    let before = work
        .transaction
        .query_opt(
            "SELECT daily_minor, monthly_minor, review_above_minor
             FROM payment_limits WHERE currency = $1::TEXT FOR UPDATE",
            &[&limit.currency],
        )
        .await?
        .map_or(Value::Null, |row| {
            as_json(
                row.get("daily_minor"),
                row.get("monthly_minor"),
                row.get("review_above_minor"),
            )
        });
    work.transaction
        .execute(
            "INSERT INTO payment_limits (currency, daily_minor, monthly_minor, review_above_minor)
             VALUES ($1::TEXT, $2, $3, $4)
             ON CONFLICT (currency) DO UPDATE SET daily_minor = EXCLUDED.daily_minor,
                 monthly_minor = EXCLUDED.monthly_minor,
                 review_above_minor = EXCLUDED.review_above_minor, updated_at = now()",
            &[
                &limit.currency,
                &limit.daily_minor,
                &limit.monthly_minor,
                &limit.review_above_minor,
            ],
        )
        .await?;
    Ok(Done::new(
        before,
        as_json(
            limit.daily_minor,
            limit.monthly_minor,
            limit.review_above_minor,
        ),
    ))
}

async fn save_item(
    work: &Work<'_>,
    code: &str,
    price: Option<i32>,
    duration_hours: Option<i32>,
    effects: Option<&BTreeMap<String, f64>>,
    active: Option<bool>,
) -> Result<Done, StaffError> {
    let row = work
        .transaction
        .query_opt(
            "SELECT category, price, duration_hours, effects, active
             FROM premium_items WHERE code = $1 FOR UPDATE",
            &[&code],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    let old_effects = row.try_get::<_, Json<BTreeMap<String, f64>>>("effects")?.0;
    let is_pack = row.get::<_, String>("category") == "resource_pack";
    let old_hours: Option<i32> = row.get("duration_hours");
    if price.is_some_and(|price| !(1..=LARGEST_PRICE).contains(&price)) {
        return Err(StaffError::Invalid("price"));
    }
    if duration_hours.is_some_and(|hours| is_pack || !(1..=8_760).contains(&hours)) {
        return Err(StaffError::Invalid("durationHours"));
    }
    if let Some(effects) = effects {
        // Which effects an item has is part of its nature; how strong they are
        // is a setting.
        let largest = if is_pack { 1e12 } else { 1_000.0 };
        let is_valid = effects.keys().eq(old_effects.keys())
            && effects
                .values()
                .all(|value| value.is_finite() && *value > 0.0 && *value <= largest);
        if !is_valid {
            return Err(StaffError::Invalid("effects"));
        }
    }
    let effects = effects.unwrap_or(&old_effects);
    let as_json = |price: i32,
                   hours: Option<i32>,
                   effects: &BTreeMap<String, f64>,
                   active: bool| {
        json!({ "price": price, "durationHours": hours, "effects": effects, "active": active })
    };
    let before = as_json(row.get("price"), old_hours, &old_effects, row.get("active"));
    let after = as_json(
        price.unwrap_or(row.get("price")),
        duration_hours.or(old_hours),
        effects,
        active.unwrap_or(row.get("active")),
    );
    work.transaction
        .execute(
            "UPDATE premium_items
             SET price = COALESCE($2, price), duration_hours = COALESCE($3, duration_hours),
                 effects = $4, active = COALESCE($5, active), updated_at = now()
             WHERE code = $1",
            &[&code, &price, &duration_hours, &Json(effects), &active],
        )
        .await?;
    let is_better = price.is_some_and(|price| price < row.get("price"))
        || duration_hours.is_some_and(|hours| old_hours.is_none_or(|old| hours > old))
        || effects
            .iter()
            .any(|(name, value)| old_effects.get(name).is_none_or(|old| value > old))
        || (active == Some(true) && !row.get::<_, bool>("active"));
    if is_better {
        set_price(work, "item", code).await?;
    }
    Ok(Done::new(before, after))
}
