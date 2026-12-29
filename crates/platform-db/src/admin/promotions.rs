//! What staff can set in the shop: codes, sales, cosmetics and the Matrix, and
//! the refund of a cosmetic (ACT-018, COS-004 to COS-011).

use platform_auth::Permission;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_postgres::types::ToSql;
use tokio_postgres::GenericClient;

use super::grants::set_price;
use super::{Done, Work};
use crate::cosmetics::{read_levels, read_sources, COSMETIC_COLUMNS};
use crate::premium::{post_entry, tell, NewEntry};
use crate::promotions::{normal_code, undo_purchase};
use crate::{
    Cosmetic, Database, MatrixLevel, MatrixSource, PremiumShopError, SaleTarget, StaffError,
    StaffTarget, COSMETIC_KINDS, COSMETIC_RARITIES,
};

const LARGEST_PRICE: i32 = 1_000_000;
const LARGEST_MONEY: i64 = 99_999_999;
const LONGEST_WINDOW: i64 = 2 * 366 * 86_400;
/// Dark Matter that one use of a code can give.
const LARGEST_GIFT: i32 = 100_000;
/// A Matrix booster is a small convenience, not a season of production.
const LONGEST_MATRIX_BOOSTER_HOURS: i32 = 72;
/// The last level can be reached by visits alone within this many days.
const LONGEST_MATRIX_DAYS: i64 = 1_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PromotionGives {
    /// Percent off.
    Percent(i32),
    /// Dark Matter off, or minor units of the currency.
    Fixed {
        amount: i32,
        currency: Option<String>,
    },
    Cosmetic(String),
    Booster(String),
    DarkMatter(i32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromotionCodeInput {
    pub code: String,
    pub gives: PromotionGives,
    /// For discounts: whether it lowers prices in money instead of Dark Matter.
    pub is_for_payments: bool,
    /// `None`: everything in its area.
    pub items: Option<Vec<String>>,
    pub allow_free: bool,
    pub description: String,
    pub is_public: bool,
    pub starts_at_unix: i64,
    pub ends_at_unix: i64,
    pub max_uses: Option<i32>,
    pub max_uses_per_player: i32,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaleInput {
    pub target: SaleTarget,
    pub code: String,
    /// Only for packs.
    pub currency: Option<String>,
    pub price: i64,
    pub starts_at_unix: i64,
    pub ends_at_unix: i64,
    pub stock: Option<i32>,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PromotionChange {
    /// Creates or replaces a code.
    Code(PromotionCodeInput),
    /// Creates a sale, or replaces the one with this number.
    Sale { id: Option<i64>, sale: SaleInput },
    /// Creates or replaces a cosmetic. Its kind never changes.
    Cosmetic(Cosmetic),
    /// Replaces the whole track.
    Matrix {
        sources: Vec<MatrixSource>,
        levels: Vec<MatrixLevel>,
    },
    AttemptLimit {
        per_hour: i32,
        lock_threshold: Option<i32>,
        lock_hours: Option<i32>,
        max_lock_hours: Option<i32>,
        new_account_days: Option<i32>,
    },
    /// Takes a cosmetic back and returns what was paid for it.
    RefundCosmetic { purchase_id: i64 },
}

/// A purchase for Dark Matter, as staff see it.
#[derive(Debug, Clone, PartialEq)]
pub struct ShopPurchaseRow {
    pub id: i64,
    pub item: String,
    pub category: String,
    pub paid: i32,
    pub regular_price: Option<i32>,
    /// The code that was used.
    pub promo_code: Option<String>,
    pub is_gift: bool,
    pub created_at_unix: i64,
    pub refunded_at_unix: Option<i64>,
    pub refundable: bool,
}

fn shop_error(error: PremiumShopError) -> StaffError {
    match error {
        PremiumShopError::NotFound(_) => StaffError::NotFound,
        PremiumShopError::Conflict(code) => StaffError::Conflict(code),
        PremiumShopError::Invalid(what) => StaffError::Invalid(what),
        other => StaffError::Database(other.to_string()),
    }
}

impl PromotionChange {
    pub(super) const fn name(&self) -> &'static str {
        match self {
            Self::Code(_) => "shop.code",
            Self::Sale { .. } => "shop.sale",
            Self::Cosmetic(_) => "shop.cosmetic",
            Self::Matrix { .. } => "shop.matrix",
            Self::AttemptLimit { .. } => "shop.code_attempts",
            Self::RefundCosmetic { .. } => "shop.refund",
        }
    }

    pub(super) const fn permission(&self) -> Permission {
        match self {
            // Dark Matter that goes back is a matter of finance (ACT-007).
            Self::RefundCosmetic { .. } => Permission::PaymentsRefund,
            // They lower prices in real money.
            Self::Code(PromotionCodeInput {
                is_for_payments: true,
                ..
            })
            | Self::Sale {
                sale:
                    SaleInput {
                        target: SaleTarget::Pack,
                        ..
                    },
                ..
            } => Permission::PaymentsPrices,
            Self::Code(_)
            | Self::Sale { .. }
            | Self::Cosmetic(_)
            | Self::Matrix { .. }
            | Self::AttemptLimit { .. } => Permission::ShopConfig,
        }
    }

    pub(super) async fn target(
        &self,
        client: &(impl GenericClient + Sync),
    ) -> Result<StaffTarget, StaffError> {
        // Checked only later, but the audit takes no name of any length.
        let short = |code: &str| code.chars().take(80).collect::<String>();
        Ok(match self {
            Self::Code(input) => StaffTarget::platform("promotion_code", short(&input.code)),
            Self::Sale { id, .. } => {
                StaffTarget::platform("shop_sale", id.map(|id| id.to_string()).unwrap_or_default())
            }
            Self::Cosmetic(cosmetic) => StaffTarget::platform("cosmetic", short(&cosmetic.code)),
            Self::Matrix { .. } => StaffTarget::platform("matrix", ""),
            Self::AttemptLimit { .. } => StaffTarget::platform("promotion_settings", ""),
            Self::RefundCosmetic { purchase_id } => {
                let row = client
                    .query_opt(
                        "SELECT player.universe_id, player.id AS owner_id
                         FROM premium_purchases AS bought
                         JOIN users AS player ON player.id = bought.user_id
                         WHERE bought.id = $1",
                        &[purchase_id],
                    )
                    .await?
                    .ok_or(StaffError::NotFound)?;
                StaffTarget::in_universe(
                    row.get("universe_id"),
                    "shop_purchase",
                    purchase_id,
                    row.get("owner_id"),
                )
            }
        })
    }

    pub(super) async fn apply(&self, work: &Work<'_>) -> Result<Done, StaffError> {
        match self {
            Self::Code(input) => save_code(work, input).await,
            Self::Sale { id, sale } => save_sale(work, *id, sale).await,
            Self::Cosmetic(cosmetic) => save_cosmetic(work, cosmetic).await,
            Self::Matrix { sources, levels } => save_matrix(work, sources, levels).await,
            Self::AttemptLimit {
                per_hour,
                lock_threshold,
                lock_hours,
                max_lock_hours,
                new_account_days,
            } => {
                save_attempt_limit(
                    work,
                    *per_hour,
                    *lock_threshold,
                    *lock_hours,
                    *max_lock_hours,
                    *new_account_days,
                )
                .await
            }
            Self::RefundCosmetic { purchase_id } => refund(work, *purchase_id).await,
        }
    }
}

const CODE_JSON: &str = "jsonb_build_object(
    'code', promotion.code, 'kind', kind, 'area', area, 'percent', percent, 'amount', amount,
    'currency', currency, 'items', items, 'reward', reward_code, 'allowFree', allow_free,
    'description', description, 'isPublic', is_public,
    'startsAt', EXTRACT(EPOCH FROM starts_at)::BIGINT,
    'endsAt', EXTRACT(EPOCH FROM ends_at)::BIGINT,
    'maxUses', max_uses, 'maxUsesPerPlayer', max_uses_per_player, 'active', active)";

const SALE_JSON: &str = "jsonb_build_object(
    'saleId', sale.id, 'type', target_kind, 'code', target_code, 'currency', sale.currency,
    'price', sale.price, 'startsAt', EXTRACT(EPOCH FROM starts_at)::BIGINT,
    'endsAt', EXTRACT(EPOCH FROM ends_at)::BIGINT, 'stock', stock, 'active', sale.active)";

/// The row before a change, or null, locked.
async fn before(
    work: &Work<'_>,
    query: &str,
    key: &(dyn ToSql + Sync),
) -> Result<Value, StaffError> {
    Ok(work
        .transaction
        .query_opt(query, &[key])
        .await?
        .map_or(Value::Null, |row| row.get(0)))
}

fn check_window(starts_at: i64, ends_at: i64) -> Result<(), StaffError> {
    // From 2020 to 2100: a value in milliseconds is a mistake.
    let is_time = |time: i64| (1_577_836_800..=4_102_444_800).contains(&time);
    if !is_time(starts_at) {
        return Err(StaffError::Invalid("startsAt"));
    }
    if !is_time(ends_at) || ends_at <= starts_at || ends_at - starts_at > LONGEST_WINDOW {
        return Err(StaffError::Invalid("endsAt"));
    }
    Ok(())
}

async fn exists(
    work: &Work<'_>,
    query: &str,
    parameters: &[&(dyn ToSql + Sync)],
) -> Result<bool, StaffError> {
    Ok(work
        .transaction
        .query_opt(query, parameters)
        .await?
        .is_some())
}

const COSMETIC_EXISTS: &str = "SELECT 1 FROM cosmetics WHERE code = $1";

async fn save_code(work: &Work<'_>, input: &PromotionCodeInput) -> Result<Done, StaffError> {
    let code = normal_code(&input.code).ok_or(StaffError::Invalid("code"))?;
    check_window(input.starts_at_unix, input.ends_at_unix)?;
    if input.description.chars().count() > 200 {
        return Err(StaffError::Invalid("description"));
    }
    if input
        .max_uses
        .is_some_and(|uses| !(1..=1_000_000).contains(&uses))
    {
        return Err(StaffError::Invalid("maxUses"));
    }
    if !(1..=1_000).contains(&input.max_uses_per_player)
        || input
            .max_uses
            .is_some_and(|uses| input.max_uses_per_player > uses)
    {
        return Err(StaffError::Invalid("maxUsesPerPlayer"));
    }
    let is_discount = matches!(
        input.gives,
        PromotionGives::Percent(_) | PromotionGives::Fixed { .. }
    );
    // Only a purchase for Dark Matter can become free, and only if staff say
    // so. A payment never does: what is given away needs no order.
    if input.allow_free && (!is_discount || input.is_for_payments) {
        return Err(StaffError::Invalid("allowFree"));
    }
    if !is_discount && (input.items.is_some() || input.is_for_payments) {
        return Err(StaffError::Invalid("items"));
    }
    let (mut percent, mut amount, mut currency, mut reward) = (None, None, None, None);
    let kind = match &input.gives {
        PromotionGives::Percent(value) => {
            let most = if input.allow_free { 100 } else { 99 };
            if !(1..=most).contains(value) {
                return Err(StaffError::Invalid("percent"));
            }
            percent = Some(*value);
            "percent"
        }
        PromotionGives::Fixed {
            amount: value,
            currency: of,
        } => {
            let most = if input.is_for_payments {
                LARGEST_MONEY
            } else {
                LARGEST_PRICE.into()
            };
            if !(1..=most).contains(&i64::from(*value)) {
                return Err(StaffError::Invalid("amount"));
            }
            if of.is_some() != input.is_for_payments {
                return Err(StaffError::Invalid("currency"));
            }
            if let Some(of) = of {
                if !exists(
                    work,
                    "SELECT 1 FROM payment_limits WHERE currency = $1::TEXT",
                    &[of],
                )
                .await?
                {
                    return Err(StaffError::Invalid("currency"));
                }
            }
            amount = Some(*value);
            currency.clone_from(of);
            "fixed"
        }
        PromotionGives::Cosmetic(code) => {
            if !exists(work, COSMETIC_EXISTS, &[code]).await? {
                return Err(StaffError::Invalid("reward"));
            }
            reward = Some(code);
            "cosmetic"
        }
        PromotionGives::Booster(code) => {
            // No resource packs: what they hold has to be produced or bought.
            if !exists(
                work,
                "SELECT 1 FROM premium_items
                 WHERE code = $1 AND active AND category <> 'resource_pack'",
                &[code],
            )
            .await?
            {
                return Err(StaffError::Invalid("reward"));
            }
            reward = Some(code);
            "booster"
        }
        PromotionGives::DarkMatter(value) => {
            if !(1..=LARGEST_GIFT).contains(value) {
                return Err(StaffError::Invalid("amount"));
            }
            amount = Some(*value);
            "dark_matter"
        }
    };
    if let Some(items) = &input.items {
        if items.is_empty() || items.len() > 100 {
            return Err(StaffError::Invalid("items"));
        }
        let known = if input.is_for_payments {
            "SELECT 1 FROM payment_packs WHERE code = $1"
        } else {
            "SELECT 1 FROM premium_items WHERE code = $1
             UNION ALL SELECT 1 FROM cosmetics WHERE code = $1 LIMIT 1"
        };
        for item in items {
            if !exists(work, known, &[item]).await? {
                return Err(StaffError::Invalid("items"));
            }
        }
    }
    let area = is_discount.then_some(if input.is_for_payments {
        "payment"
    } else {
        "shop"
    });
    let query = format!(
        "SELECT {CODE_JSON} FROM promotion_codes AS promotion WHERE code = $1 FOR NO KEY UPDATE"
    );
    let old = before(work, &query, &code).await?;
    // Turning a code for payments into another one also changes what is paid.
    if old["area"] == "payment" && !input.is_for_payments {
        return Err(StaffError::Conflict("code_for_payments"));
    }
    set_price(work, "code", &code).await?;
    let row = work
        .transaction
        .query_one(
            &format!(
                "INSERT INTO promotion_codes AS promotion
                    (code, kind, area, percent, amount, currency, items, reward_code, allow_free,
                     description, is_public, starts_at, ends_at, max_uses, max_uses_per_player,
                     active, created_by)
                 VALUES ($1, $2, $3, $4, $5, $6::TEXT, $7, $8, $9, $10, $11,
                         to_timestamp($12::BIGINT), to_timestamp($13::BIGINT), $14, $15, $16, $17)
                 ON CONFLICT (code) DO UPDATE SET kind = EXCLUDED.kind, area = EXCLUDED.area,
                     percent = EXCLUDED.percent, amount = EXCLUDED.amount,
                     currency = EXCLUDED.currency, items = EXCLUDED.items,
                     reward_code = EXCLUDED.reward_code, allow_free = EXCLUDED.allow_free,
                     description = EXCLUDED.description, is_public = EXCLUDED.is_public,
                     starts_at = EXCLUDED.starts_at, ends_at = EXCLUDED.ends_at,
                     max_uses = EXCLUDED.max_uses,
                     max_uses_per_player = EXCLUDED.max_uses_per_player,
                     active = EXCLUDED.active, updated_at = now()
                 RETURNING {CODE_JSON}"
            ),
            &[
                &code,
                &kind,
                &area,
                &percent,
                &amount,
                &currency,
                &input.items,
                &reward,
                &input.allow_free,
                &input.description,
                &input.is_public,
                &input.starts_at_unix,
                &input.ends_at_unix,
                &input.max_uses,
                &input.max_uses_per_player,
                &input.active,
                &work.staff_id,
            ],
        )
        .await?;
    Ok(Done::new(old, row.get(0)))
}

async fn save_sale(work: &Work<'_>, id: Option<i64>, sale: &SaleInput) -> Result<Done, StaffError> {
    check_window(sale.starts_at_unix, sale.ends_at_unix)?;
    if sale.currency.is_some() != (sale.target == SaleTarget::Pack) {
        return Err(StaffError::Invalid("currency"));
    }
    if sale
        .stock
        .is_some_and(|stock| !(1..=1_000_000).contains(&stock))
    {
        return Err(StaffError::Invalid("stock"));
    }
    let regular = match sale.target {
        SaleTarget::Item => {
            work.transaction
                .query_opt(
                    "SELECT price::BIGINT FROM premium_items WHERE code = $1",
                    &[&sale.code],
                )
                .await?
        }
        SaleTarget::Cosmetic => {
            work.transaction
                .query_opt(
                    "SELECT price::BIGINT FROM cosmetics WHERE code = $1 AND price IS NOT NULL",
                    &[&sale.code],
                )
                .await?
        }
        SaleTarget::Pack => {
            work.transaction
                .query_opt(
                    "SELECT amount_minor FROM payment_pack_prices
                     WHERE pack_code = $1 AND currency = $2::TEXT",
                    &[&sale.code, &sale.currency],
                )
                .await?
        }
    };
    let regular: i64 = regular.ok_or(StaffError::Invalid("code"))?.get(0);
    if !(1..=LARGEST_MONEY).contains(&sale.price) || sale.price >= regular {
        return Err(StaffError::Invalid("price"));
    }
    let target = sale.target.key();
    let Some(id) = id else {
        let row = work
            .transaction
            .query_one(
                &format!(
                    "INSERT INTO shop_sales AS sale
                        (target_kind, target_code, currency, price, starts_at, ends_at, stock,
                         active, created_by)
                     VALUES ($1, $2, $3::TEXT, $4, to_timestamp($5::BIGINT),
                             to_timestamp($6::BIGINT), $7, $8, $9)
                     RETURNING {SALE_JSON}"
                ),
                &[
                    &target,
                    &sale.code,
                    &sale.currency,
                    &sale.price,
                    &sale.starts_at_unix,
                    &sale.ends_at_unix,
                    &sale.stock,
                    &sale.active,
                    &work.staff_id,
                ],
            )
            .await?;
        let created: Value = row.get(0);
        set_price(work, "sale", &created["saleId"].to_string()).await?;
        return Ok(Done::new(Value::Null, created));
    };
    set_price(work, "sale", &id.to_string()).await?;
    let query =
        format!("SELECT {SALE_JSON} FROM shop_sales AS sale WHERE id = $1 FOR NO KEY UPDATE");
    let old = before(work, &query, &id).await?;
    if old.is_null() {
        return Err(StaffError::NotFound);
    }
    // What was sold stays sold, at the thing it was sold for.
    if old["type"] != target || old["code"] != *sale.code || old["currency"] != json!(sale.currency)
    {
        return Err(StaffError::Conflict("sale_of_something_else"));
    }
    let sold: i64 = work
        .transaction
        .query_one(
            "SELECT COUNT(*) FROM shop_discount_uses WHERE sale_id = $1 AND state <> 'released'",
            &[&id],
        )
        .await?
        .get(0);
    if sale.stock.is_some_and(|stock| i64::from(stock) < sold) {
        return Err(StaffError::Conflict("stock_below_sold"));
    }
    let row = work
        .transaction
        .query_one(
            &format!(
                "UPDATE shop_sales AS sale
                 SET price = $2, starts_at = to_timestamp($3::BIGINT),
                     ends_at = to_timestamp($4::BIGINT), stock = $5, active = $6,
                     updated_at = now()
                 WHERE id = $1 RETURNING {SALE_JSON}"
            ),
            &[
                &id,
                &sale.price,
                &sale.starts_at_unix,
                &sale.ends_at_unix,
                &sale.stock,
                &sale.active,
            ],
        )
        .await?;
    Ok(Done::new(old, row.get(0)))
}

/// Lower case with hyphens, as in codes and names of styles.
fn is_slug(text: &str) -> bool {
    (1..=60).contains(&text.len())
        && text.starts_with(|first: char| first.is_ascii_lowercase())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn staff_json(cosmetic: &Cosmetic) -> Value {
    let mut shown = cosmetic.as_json();
    shown["active"] = cosmetic.active.into();
    shown["stockUsed"] = cosmetic.stock_used.into();
    shown
}

async fn save_cosmetic(work: &Work<'_>, new: &Cosmetic) -> Result<Done, StaffError> {
    for (is_valid, name) in [
        (is_slug(&new.code), "code"),
        (COSMETIC_KINDS.contains(&new.kind.as_str()), "kind"),
        (COSMETIC_RARITIES.contains(&new.rarity.as_str()), "rarity"),
        (
            !new.name.trim().is_empty() && new.name.chars().count() <= 80,
            "name",
        ),
        (new.description.chars().count() <= 300, "description"),
        (is_slug(&new.style), "style"),
        (
            new.target.as_ref().is_none_or(|target| {
                (1..=40).contains(&target.len())
                    && target.bytes().all(|byte| byte.is_ascii_alphabetic())
            }),
            "target",
        ),
        (
            new.price
                .is_none_or(|price| (1..=LARGEST_PRICE).contains(&price)),
            "price",
        ),
        (
            new.matrix_level
                .is_none_or(|level| (1..=10).contains(&level)),
            "matrixLevel",
        ),
        (
            new.stock_limit
                .is_none_or(|cap| new.kind == "avatar" && (1..=1_000_000_000).contains(&cap)),
            "stockLimit",
        ),
    ] {
        if !is_valid {
            return Err(StaffError::Invalid(name));
        }
    }
    let old = work
        .transaction
        .query_opt(
            &format!("SELECT {COSMETIC_COLUMNS} FROM cosmetics WHERE code = $1 FOR UPDATE"),
            &[&new.code],
        )
        .await?
        .as_ref()
        .map(Cosmetic::read);
    // Players wear one of each kind.
    if old.as_ref().is_some_and(|old| old.kind != new.kind) {
        return Err(StaffError::Conflict("kind_is_fixed"));
    }
    // Each effect has a fixed renderer. Price, level and availability remain editable.
    if matches!(
        new.kind.as_str(),
        "fleet_beam" | "defense_beam" | "dome_shield"
    ) {
        if old.is_none() {
            return Err(StaffError::Invalid("code"));
        }
        if new.style != new.code {
            return Err(StaffError::Invalid("style"));
        }
        if new.target.is_some() {
            return Err(StaffError::Invalid("target"));
        }
    }
    let issued = old.as_ref().map_or(0, |item| item.stock_used);
    if new.stock_limit.is_some_and(|cap| i64::from(cap) < issued) {
        return Err(StaffError::Invalid("stockLimit"));
    }
    let saved = work
        .transaction
        .query_one(
            &format!(
                "INSERT INTO cosmetics
                (code, kind, rarity, name, description, style, target, price, matrix_level,
                 active, stock_limit, position)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11,
                     (SELECT COALESCE(MAX(position), 0) + 1 FROM cosmetics))
             ON CONFLICT (code) DO UPDATE SET rarity = EXCLUDED.rarity, name = EXCLUDED.name,
                 description = EXCLUDED.description, style = EXCLUDED.style,
                 target = EXCLUDED.target, price = EXCLUDED.price,
                 matrix_level = EXCLUDED.matrix_level, active = EXCLUDED.active,
                 stock_limit = EXCLUDED.stock_limit, updated_at = now()
             RETURNING {COSMETIC_COLUMNS}"
            ),
            &[
                &new.code,
                &new.kind,
                &new.rarity,
                &new.name.trim(),
                &new.description,
                &new.style,
                &new.target,
                &new.price,
                &new.matrix_level,
                &new.active,
                &new.stock_limit,
            ],
        )
        .await?;
    let is_better = old.as_ref().is_none_or(|old| {
        new.price
            .is_some_and(|price| old.price.is_none_or(|old| price < old))
            || new.matrix_level < old.matrix_level
            || old
                .stock_limit
                .is_some_and(|cap| new.stock_limit.is_none_or(|next| next > cap))
            || (new.active && !old.active)
    });
    if is_better {
        set_price(work, "cosmetic", &new.code).await?;
    }
    Ok(Done::new(
        old.as_ref().map_or(Value::Null, staff_json),
        staff_json(&Cosmetic::read(&saved)),
    ))
}

fn matrix_json(sources: &[MatrixSource], levels: &[MatrixLevel]) -> Value {
    json!({
        "sources": sources.iter().map(|source| json!({
            "source": source.source, "points": source.points, "per": source.per,
        })).collect::<Vec<_>>(),
        "levels": levels.iter().map(|level| json!({
            "level": level.level, "points": level.points,
            "cosmetic": level.cosmetic, "booster": level.booster,
        })).collect::<Vec<_>>(),
    })
}

async fn save_matrix(
    work: &Work<'_>,
    sources: &[MatrixSource],
    levels: &[MatrixLevel],
) -> Result<Done, StaffError> {
    let mut names: Vec<&str> = sources
        .iter()
        .map(|source| source.source.as_str())
        .collect();
    names.sort_unstable();
    let are_sources = names == ["purchase", "score", "visit"]
        && sources.iter().all(|source| {
            (0..=10_000).contains(&source.points)
                && (1..=1_000_000_000).contains(&source.per)
                && (source.source != "visit" || (source.points > 0 && source.per == 1))
        });
    if !are_sources {
        return Err(StaffError::Invalid("sources"));
    }
    let is_track = levels.len() == 10
        && levels
            .iter()
            .zip(1..)
            .all(|(level, number)| level.level == number)
        && levels[0].points >= 1
        && levels
            .windows(2)
            .all(|pair| pair[0].points < pair[1].points)
        && levels
            .iter()
            .all(|level| level.cosmetic.is_none() || level.booster.is_none());
    if !is_track {
        return Err(StaffError::Invalid("levels"));
    }
    // COS-010: who never pays gets there too.
    let by_visits: i64 = sources
        .iter()
        .filter(|source| source.source == "visit")
        .map(|source| i64::from(source.points) * LONGEST_MATRIX_DAYS)
        .sum();
    if levels[9].points > by_visits {
        return Err(StaffError::Invalid("levels_out_of_reach"));
    }
    for level in levels {
        if let Some(code) = &level.cosmetic {
            if !exists(work, COSMETIC_EXISTS, &[code]).await? {
                return Err(StaffError::Invalid("reward"));
            }
        }
        if let Some(code) = &level.booster {
            if !exists(
                work,
                "SELECT 1 FROM premium_items WHERE code = $1 AND active
                   AND category = 'booster' AND duration_hours <= $2",
                &[code, &LONGEST_MATRIX_BOOSTER_HOURS],
            )
            .await?
            {
                return Err(StaffError::Invalid("reward"));
            }
        }
    }
    work.transaction
        .batch_execute("LOCK TABLE matrix_levels, matrix_sources IN SHARE ROW EXCLUSIVE MODE")
        .await?;
    let old = matrix_json(
        &read_sources(&**work.transaction)
            .await
            .map_err(shop_error)?,
        &read_levels(&**work.transaction).await.map_err(shop_error)?,
    );
    for source in sources {
        work.transaction
            .execute(
                "INSERT INTO matrix_sources (source, points, per) VALUES ($1, $2, $3)
                 ON CONFLICT (source) DO UPDATE SET points = EXCLUDED.points,
                     per = EXCLUDED.per, updated_at = now()",
                &[&source.source, &source.points, &source.per],
            )
            .await?;
    }
    for level in levels {
        work.transaction
            .execute(
                "INSERT INTO matrix_levels (level, points, cosmetic_code, booster_code)
                 VALUES ($1, $2, $3, $4)
                 ON CONFLICT (level) DO UPDATE SET points = EXCLUDED.points,
                     cosmetic_code = EXCLUDED.cosmetic_code,
                     booster_code = EXCLUDED.booster_code, updated_at = now()",
                &[&level.level, &level.points, &level.cosmetic, &level.booster],
            )
            .await?;
    }
    set_price(work, "matrix", "").await?;
    Ok(Done::new(old, matrix_json(sources, levels)))
}

async fn save_attempt_limit(
    work: &Work<'_>,
    per_hour: i32,
    threshold: Option<i32>,
    hours: Option<i32>,
    cap: Option<i32>,
    days: Option<i32>,
) -> Result<Done, StaffError> {
    let old = before(work,"SELECT shop_code_policy(NULL)-'lockedUntil' FROM promotion_settings WHERE id=$1 FOR UPDATE",&true).await?;
    let setting = |wanted: Option<i32>, field: &str| {
        wanted.unwrap_or_else(|| old[field].as_i64().unwrap_or(-1) as i32)
    };
    let threshold = setting(threshold, "lockThreshold");
    let hours = setting(hours, "lockHours");
    let cap = setting(cap, "maxLockHours");
    let days = setting(days, "newAccountDays");
    if !(1..=100).contains(&per_hour)
        || !(1..=1000).contains(&threshold)
        || !(1..=144).contains(&hours)
        || !(hours..=144).contains(&cap)
        || !(0..=365).contains(&days)
    {
        return Err(StaffError::Invalid("attemptsPerHour"));
    }
    work.transaction
        .execute(
            "UPDATE promotion_settings SET attempts_per_hour=$1,lock_threshold=$2,lock_hours=$3,
         max_lock_hours=$4,new_account_days=$5,updated_at=now() WHERE id=TRUE",
            &[&per_hour, &threshold, &hours, &cap, &days],
        )
        .await?;
    Ok(Done::new(
        old,
        json!({"attemptsPerHour":per_hour,"lockThreshold":threshold,"lockHours":hours,"maxLockHours":cap,"newAccountDays":days}),
    ))
}

async fn refund(work: &Work<'_>, purchase_id: i64) -> Result<Done, StaffError> {
    // The player first, as a purchase does.
    let user_id: i32 = work
        .transaction
        .query_opt(
            "SELECT player.id FROM premium_purchases AS bought
             JOIN users AS player ON player.id = bought.user_id
             WHERE bought.id = $1 FOR NO KEY UPDATE OF player",
            &[&purchase_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?
        .get("id");
    let bought = work
        .transaction
        .query_one(
            "SELECT item_code, price, item->>'category' AS category,
                    refunded_at IS NOT NULL AS refunded
             FROM premium_purchases WHERE id = $1 FOR UPDATE",
            &[&purchase_id],
        )
        .await?;
    if bought.get("refunded") {
        return Err(StaffError::Conflict("already_refunded"));
    }
    // A booster has run and resources are spent: neither can be taken back.
    if bought.get::<_, Option<String>>("category").as_deref() != Some("cosmetic") {
        return Err(StaffError::Conflict("not_refundable"));
    }
    let paid: i32 = bought.get("price");
    let item: String = bought.get("item_code");
    work.transaction
        .execute(
            "UPDATE premium_purchases SET refunded_at = now(), refunded_by = $2 WHERE id = $1",
            &[&purchase_id, &work.staff_id],
        )
        .await?;
    if paid > 0 {
        let entry = NewEntry {
            user_id,
            amount: paid,
            kind: "shop_refund",
            reference: Some(&purchase_id.to_string()),
            note: None,
            staff_id: Some(work.staff_id),
        };
        if post_entry(work.transaction, &entry).await?.is_none() {
            return Err(StaffError::Conflict("already_refunded"));
        }
    }
    undo_purchase(work.transaction, user_id, purchase_id)
        .await
        .map_err(shop_error)?;
    tell(
        work.transaction,
        user_id,
        json!({ "event": "shop_refund", "item": item, "darkMatter": paid }),
    )
    .await
    .map_err(shop_error)?;
    Ok(Done::new(
        json!({ "refunded": false }),
        json!({ "purchaseId": purchase_id, "item": item, "refunded": true, "darkMatter": paid }),
    ))
}

impl Database {
    /// Codes with their uses, sales, cosmetics, the Matrix and the limit of
    /// attempts, all as staff edit them.
    pub async fn promotion_configuration(&self) -> Result<Value, StaffError> {
        let client = self.pool.get().await?;
        let codes = client
            .query(
                &format!(
                    "SELECT {CODE_JSON} || jsonb_build_object(
                         'uses', (SELECT COUNT(*) FROM shop_discount_uses
                                  WHERE code_id = promotion.id AND state = 'used'),
                         'reserved', (SELECT COUNT(*) FROM shop_discount_uses
                                      WHERE code_id = promotion.id AND state = 'reserved'))
                     FROM promotion_codes AS promotion ORDER BY id DESC LIMIT 500"
                ),
                &[],
            )
            .await?;
        let sales = client
            .query(
                &format!(
                    "SELECT {SALE_JSON} || jsonb_build_object(
                         'sold', (SELECT COUNT(*) FROM shop_discount_uses
                                  WHERE sale_id = sale.id AND state = 'used'),
                         'reserved', (SELECT COUNT(*) FROM shop_discount_uses
                                      WHERE sale_id = sale.id AND state = 'reserved'))
                     FROM shop_sales AS sale ORDER BY id DESC LIMIT 500"
                ),
                &[],
            )
            .await?;
        let cosmetics = client
            .query(
                &format!("SELECT {COSMETIC_COLUMNS} FROM cosmetics ORDER BY position, code"),
                &[],
            )
            .await?;
        let attempts: Value = client
            .query_one("SELECT shop_code_policy(NULL)-'lockedUntil' ", &[])
            .await?
            .get(0);
        let list = |rows: &[tokio_postgres::Row]| -> Vec<Value> {
            rows.iter().map(|row| row.get(0)).collect()
        };
        Ok(json!({
            "codes": list(&codes),
            "sales": list(&sales),
            "cosmetics": cosmetics.iter()
                .map(|row| staff_json(&Cosmetic::read(row))).collect::<Vec<_>>(),
            "matrix": matrix_json(
                &read_sources(&**client).await.map_err(shop_error)?,
                &read_levels(&**client).await.map_err(shop_error)?,
            ),
            "attemptsPerHour": attempts["attemptsPerHour"],
            "codePolicy": attempts,
        }))
    }

    /// What a player bought for Dark Matter, newest first.
    pub async fn shop_purchases_of(
        &self,
        user_id: i32,
        before: Option<i64>,
    ) -> Result<Vec<ShopPurchaseRow>, StaffError> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                &format!(
                    "SELECT bought.id, bought.item_code, bought.item->>'category' AS category,
                        bought.price, bought.regular_price, bought.recipient_id IS NOT NULL AS gift,
                        EXTRACT(EPOCH FROM bought.created_at)::BIGINT AS created,
                        EXTRACT(EPOCH FROM bought.refunded_at)::BIGINT AS refunded,
                        (SELECT promotion.code FROM shop_discount_uses AS taken
                         JOIN promotion_codes AS promotion ON promotion.id = taken.code_id
                         WHERE taken.purchase_id = bought.id LIMIT 1) AS promo_code
                 FROM premium_purchases AS bought
                 WHERE bought.user_id = $1 AND {}
                 ORDER BY bought.created_at DESC, bought.id DESC LIMIT 100",
                    crate::older_than("premium_purchases", "bought.", "created_at", "$2::BIGINT")
                ),
                &[&user_id, &before],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| {
                let category: String = row.get::<_, Option<String>>("category").unwrap_or_default();
                let refunded_at_unix: Option<i64> = row.get("refunded");
                ShopPurchaseRow {
                    id: row.get("id"),
                    item: row.get("item_code"),
                    paid: row.get("price"),
                    regular_price: row.get("regular_price"),
                    promo_code: row.get("promo_code"),
                    is_gift: row.get("gift"),
                    created_at_unix: row.get("created"),
                    refundable: category == "cosmetic" && refunded_at_unix.is_none(),
                    refunded_at_unix,
                    category,
                }
            })
            .collect())
    }
}
