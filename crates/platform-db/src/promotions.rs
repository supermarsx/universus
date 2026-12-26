//! Promotion codes and timed sales (COS-004 to COS-008).
//!
//! [`quote`] is the only place that works out what something costs now. A
//! purchase or an order asks it inside its own transaction, and then
//! [`record_use`] writes down what it took. Limits and stock are counted from
//! those rows while the code or sale is locked, so nothing is used twice.
//!
//! An order for money holds its code or sale from the moment it is placed.
//! Step 240 gives it back when the order is cancelled or expires.

use game_premium::{discounted, Discount};
use serde_json::{json, Value};
use tokio_postgres::{GenericClient, Transaction};

use crate::admin::is_own_price;
use crate::cosmetics::give_cosmetic;
use crate::premium::{start_effect, PremiumItem, ITEM_COLUMNS};
use crate::{
    email_is_verified, post_dark_matter, Database, PremiumCategory, PremiumPurchaseInput,
    PremiumShopError,
};

/// An order whose payment failed cannot be paid again after this time, and no
/// longer holds its code or stock.
const STALE_ORDER: &str = "INTERVAL '2 hours'";

/// A sale runs now and still has stock. For the alias `sale`.
const RUNNING: &str =
    "sale.active AND sale.starts_at <= clock_timestamp() AND sale.ends_at > clock_timestamp()";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaleTarget {
    /// A booster, officer or resource pack.
    Item,
    Cosmetic,
    /// Dark Matter for money.
    Pack,
}

impl SaleTarget {
    pub const ALL: [Self; 3] = [Self::Item, Self::Cosmetic, Self::Pack];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Item => "item",
            Self::Cosmetic => "cosmetic",
            Self::Pack => "pack",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|target| target.key() == key)
    }
}

/// A sale that runs now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningSale {
    pub id: i64,
    pub target: SaleTarget,
    pub code: String,
    /// `None`: Dark Matter.
    pub currency: Option<String>,
    pub price: i64,
    pub regular_price: i64,
    pub ends_at_unix: i64,
    /// `None`: any number.
    pub stock_left: Option<i64>,
}

/// Something with a price.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Priced<'a> {
    pub target: SaleTarget,
    pub code: &'a str,
    pub currency: Option<&'a str>,
    pub regular: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoweredBy {
    Code(i64),
    Sale(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Quote {
    pub regular: i64,
    pub price: i64,
    pub by: Option<LoweredBy>,
}

/// What a discount use belongs to.
#[derive(Debug, Clone, Copy)]
pub(crate) enum UsedFor {
    Purchase(i64),
    /// Reserved until it is paid.
    Order(i64),
}

/// Every running sale of these targets, the best one for each thing.
pub(crate) async fn running_sales(
    client: &(impl GenericClient + Sync),
    targets: &[SaleTarget],
) -> Result<Vec<RunningSale>, PremiumShopError> {
    let targets: Vec<&str> = targets.iter().map(|target| target.key()).collect();
    let rows = client
        .query(
            &format!(
                "SELECT DISTINCT ON (target_kind, target_code, currency) * FROM (
                     SELECT sale.id, sale.target_kind, sale.target_code,
                            sale.currency::TEXT AS currency, sale.price,
                            COALESCE(item.price::BIGINT, cosmetic.price::BIGINT,
                                     pack.amount_minor) AS regular,
                            EXTRACT(EPOCH FROM sale.ends_at)::BIGINT AS ends,
                            sale.stock - used.number AS stock_left
                     FROM shop_sales AS sale
                     LEFT JOIN premium_items AS item ON sale.target_kind = 'item'
                          AND item.code = sale.target_code
                     LEFT JOIN cosmetics AS cosmetic ON sale.target_kind = 'cosmetic'
                          AND cosmetic.code = sale.target_code
                     LEFT JOIN payment_pack_prices AS pack ON sale.target_kind = 'pack'
                          AND pack.pack_code = sale.target_code AND pack.currency = sale.currency
                     CROSS JOIN LATERAL (
                         SELECT COUNT(*) AS number FROM shop_discount_uses AS taken
                         WHERE sale.stock IS NOT NULL AND taken.sale_id = sale.id
                           AND taken.state <> 'released'
                     ) AS used
                     WHERE {RUNNING} AND sale.target_kind = ANY($1)
                 ) AS sale
                 WHERE price < regular AND (stock_left IS NULL OR stock_left > 0)
                 ORDER BY target_kind, target_code, currency, price, id"
            ),
            &[&targets],
        )
        .await?;
    rows.iter()
        .map(|row| {
            let target: String = row.get("target_kind");
            Ok(RunningSale {
                id: row.get("id"),
                target: SaleTarget::parse(&target)
                    .ok_or_else(|| PremiumShopError::Database(format!("a sale of {target}")))?,
                code: row.get("target_code"),
                currency: row.get("currency"),
                price: row.get("price"),
                regular_price: row.get("regular"),
                ends_at_unix: row.get("ends"),
                stock_left: row.get("stock_left"),
            })
        })
        .collect()
}

/// Gives back what orders hold that were not paid and cannot be any more. The
/// caller holds the lock on the code or sale.
async fn release_stale_orders(
    transaction: &Transaction<'_>,
    by: LoweredBy,
) -> Result<(), PremiumShopError> {
    let (column, id) = by.column();
    transaction
        .execute(
            &format!(
                "UPDATE shop_discount_uses AS taken SET state = 'released', updated_at = now()
                 FROM payment_orders AS ordered
                 WHERE taken.{column} = $1 AND taken.state = 'reserved'
                   AND ordered.id = taken.order_id AND ordered.status = 'failed'
                   AND ordered.credited = 0
                   AND COALESCE(ordered.checkout_started_at, ordered.created_at)
                       < now() - {STALE_ORDER}"
            ),
            &[&id],
        )
        .await?;
    Ok(())
}

impl LoweredBy {
    const fn column(self) -> (&'static str, i64) {
        match self {
            Self::Code(id) => ("code_id", id),
            Self::Sale(id) => ("sale_id", id),
        }
    }
}

/// The lowest sale price that can be had now. Holds the last pieces for this
/// transaction.
async fn sale_price(
    transaction: &Transaction<'_>,
    priced: Priced<'_>,
) -> Result<Option<(i64, i64)>, PremiumShopError> {
    let sales = transaction
        .query(
            &format!(
                "SELECT sale.id, sale.price, sale.stock FROM shop_sales AS sale
                 WHERE sale.target_kind = $1 AND sale.target_code = $2
                   AND sale.currency::TEXT IS NOT DISTINCT FROM $3::TEXT
                   AND sale.price < $4 AND {RUNNING}
                 ORDER BY sale.price, sale.id"
            ),
            &[
                &priced.target.key(),
                &priced.code,
                &priced.currency,
                &priced.regular,
            ],
        )
        .await?;
    for sale in sales {
        let id: i64 = sale.get("id");
        if sale.get::<_, Option<i32>>("stock").is_none() {
            return Ok(Some((id, sale.get("price"))));
        }
        transaction
            .query(
                "SELECT id FROM shop_sales WHERE id = $1 FOR NO KEY UPDATE",
                &[&id],
            )
            .await?;
        release_stale_orders(transaction, LoweredBy::Sale(id)).await?;
        // Asked again: others may have bought, and time has passed, while this
        // one waited for the lock.
        let left = transaction
            .query_opt(
                &format!(
                    "SELECT sale.price FROM shop_sales AS sale
                     WHERE sale.id = $1 AND sale.price < $2 AND {RUNNING}
                       AND (sale.stock IS NULL OR sale.stock > (
                           SELECT COUNT(*) FROM shop_discount_uses
                           WHERE sale_id = sale.id AND state <> 'released'))"
                ),
                &[&id, &priced.regular],
            )
            .await?;
        if let Some(sale) = left {
            return Ok(Some((id, sale.get("price"))));
        }
    }
    Ok(None)
}

#[derive(Debug, Clone, PartialEq)]
enum CodeKind {
    Discount {
        discount: Discount,
        area: String,
        currency: Option<String>,
        items: Option<Vec<String>>,
        allow_free: bool,
    },
    Cosmetic(String),
    Booster(String),
    DarkMatter(i32),
}

#[derive(Debug, Clone, PartialEq)]
struct UsableCode {
    id: i64,
    /// As it is stored.
    code: String,
    kind: CodeKind,
    ends_at_unix: i64,
}

impl UsableCode {
    /// The lowered price, or `None` if the code is not for this.
    fn price(&self, priced: Priced<'_>) -> Option<i64> {
        let CodeKind::Discount {
            discount,
            area,
            currency,
            items,
            allow_free,
        } = &self.kind
        else {
            return None;
        };
        let is_payment = priced.target == SaleTarget::Pack;
        let is_for_this = (area == "payment") == is_payment
            && items
                .as_ref()
                .is_none_or(|items| items.iter().any(|item| item == priced.code))
            && currency
                .as_deref()
                .is_none_or(|currency| priced.currency == Some(currency));
        // Whatever staff set, a payment is never free.
        is_for_this
            .then(|| discounted(priced.regular, *discount, *allow_free && !is_payment))
            .flatten()
    }
}

/// How codes are stored: in capitals, without spaces around them.
pub(crate) fn normal_code(code: &str) -> Option<String> {
    let code = code.trim().to_ascii_uppercase();
    let is_valid = (4..=40).contains(&code.len())
        && !code.starts_with('-')
        && code
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'-');
    is_valid.then_some(code)
}

/// A code that this player can use now. It stays locked, so what is counted
/// here is still true when the use is recorded. The caller has locked the
/// player.
async fn usable_code(
    transaction: &Transaction<'_>,
    user_id: i32,
    code: &str,
) -> Result<UsableCode, PremiumShopError> {
    let unknown = PremiumShopError::Conflict("code_unknown");
    let Some(code) = normal_code(code) else {
        return Err(unknown);
    };
    let Some(locked) = transaction
        .query_opt(
            "SELECT id FROM promotion_codes WHERE code = $1 FOR NO KEY UPDATE",
            &[&code],
        )
        .await?
    else {
        return Err(unknown);
    };
    let id: i64 = locked.get("id");
    release_stale_orders(transaction, LoweredBy::Code(id)).await?;
    // Read after the lock, or a use that was made meanwhile would be missing.
    let row = transaction
        .query_one(
            "SELECT kind, area, percent, amount, currency::TEXT AS currency, items, reward_code,
                    allow_free, max_uses, max_uses_per_player,
                    active AND starts_at <= clock_timestamp() AS open,
                    ends_at <= clock_timestamp() AS over,
                    EXTRACT(EPOCH FROM ends_at)::BIGINT AS ends,
                    (SELECT COUNT(*) FROM shop_discount_uses
                     WHERE code_id = promotion_codes.id AND state <> 'released') AS uses,
                    (SELECT COUNT(*) FROM shop_discount_uses
                     WHERE code_id = promotion_codes.id AND state <> 'released'
                       AND user_id = $2) AS own_uses
             FROM promotion_codes WHERE id = $1",
            &[&id, &user_id],
        )
        .await?;
    // Nobody learns that a code exists which is switched off or not open yet.
    if !row.get::<_, bool>("open") {
        return Err(unknown);
    }
    if row.get("over") {
        return Err(PremiumShopError::Conflict("code_expired"));
    }
    if row.get::<_, i64>("own_uses") >= i64::from(row.get::<_, i32>("max_uses_per_player")) {
        return Err(PremiumShopError::Conflict("code_already_used"));
    }
    if row
        .get::<_, Option<i32>>("max_uses")
        .is_some_and(|most| row.get::<_, i64>("uses") >= i64::from(most))
    {
        return Err(PremiumShopError::Conflict("code_used_up"));
    }
    let broken = || PremiumShopError::Database(format!("promotion code {id} is incomplete"));
    let amount: Option<i32> = row.get("amount");
    let reward: Option<String> = row.get("reward_code");
    let discount = |discount| -> Result<CodeKind, PremiumShopError> {
        Ok(CodeKind::Discount {
            discount,
            area: row.get::<_, Option<_>>("area").ok_or_else(broken)?,
            currency: row.get("currency"),
            items: row.get("items"),
            allow_free: row.get("allow_free"),
        })
    };
    let kind = match row.get("kind") {
        "percent" => discount(Discount::Percent(
            row.get::<_, Option<_>>("percent").ok_or_else(broken)?,
        ))?,
        "fixed" => discount(Discount::Fixed(amount.ok_or_else(broken)?.into()))?,
        "cosmetic" => CodeKind::Cosmetic(reward.ok_or_else(broken)?),
        "booster" => CodeKind::Booster(reward.ok_or_else(broken)?),
        "dark_matter" => CodeKind::DarkMatter(amount.ok_or_else(broken)?),
        _ => return Err(broken()),
    };
    Ok(UsableCode {
        id,
        code,
        kind,
        ends_at_unix: row.get("ends"),
    })
}

/// What something costs now, for this player and with this code. A code and a
/// sale do not add up: the lower price counts, and a code that is not needed
/// is not used (COS-008). The caller has locked the player.
pub(crate) async fn quote(
    transaction: &Transaction<'_>,
    user_id: i32,
    priced: Priced<'_>,
    code: Option<&str>,
) -> Result<Quote, PremiumShopError> {
    // Always the sale before the code, so that two buyers never wait for each
    // other.
    let sale = sale_price(transaction, priced).await?;
    let mut quote = Quote {
        regular: priced.regular,
        price: priced.regular,
        by: None,
    };
    if let Some((id, price)) = sale {
        quote.price = price;
        quote.by = Some(LoweredBy::Sale(id));
    }
    if let Some(code) = code {
        let code = usable_code(transaction, user_id, code).await?;
        let price = code
            .price(priced)
            .ok_or(PremiumShopError::Conflict("code_not_applicable"))?;
        if price < quote.price {
            refuse_own_price(transaction, user_id, "code", &code.code).await?;
            quote.price = price;
            quote.by = Some(LoweredBy::Code(code.id));
        }
    }
    if let Some(LoweredBy::Sale(id)) = quote.by {
        refuse_own_price(transaction, user_id, "sale", &id.to_string()).await?;
    }
    refuse_own_price(transaction, user_id, priced.target.key(), priced.code).await?;
    Ok(quote)
}

/// Staff do not buy at a price that they or their household set (ACT-023).
pub(crate) async fn refuse_own_price(
    transaction: &Transaction<'_>,
    user_id: i32,
    kind: &str,
    thing: &str,
) -> Result<(), PremiumShopError> {
    if is_own_price(transaction, user_id, kind, thing).await? {
        Err(PremiumShopError::Conflict("own_price"))
    } else {
        Ok(())
    }
}

/// Writes down that a purchase or order took a code or a sale price.
pub(crate) async fn record_use(
    transaction: &Transaction<'_>,
    user_id: i32,
    quote: &Quote,
    used_for: UsedFor,
) -> Result<(), PremiumShopError> {
    let Some(by) = quote.by else {
        return Ok(());
    };
    let (code_id, sale_id) = match by {
        LoweredBy::Code(id) => (Some(id), None),
        LoweredBy::Sale(id) => (None, Some(id)),
    };
    let (purchase_id, order_id, state) = match used_for {
        UsedFor::Purchase(id) => (Some(id), None, "used"),
        UsedFor::Order(id) => (None, Some(id), "reserved"),
    };
    transaction
        .execute(
            "INSERT INTO shop_discount_uses
                (user_id, code_id, sale_id, purchase_id, order_id, state, regular_price, price)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            &[
                &user_id,
                &code_id,
                &sale_id,
                &purchase_id,
                &order_id,
                &state,
                &quote.regular,
                &quote.price,
            ],
        )
        .await?;
    Ok(())
}

/// A code that everybody may see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicPromotion {
    pub code: String,
    pub kind: String,
    pub area: Option<String>,
    pub percent: Option<i32>,
    pub amount: Option<i32>,
    pub currency: Option<String>,
    pub items: Option<Vec<String>>,
    pub reward: Option<String>,
    pub description: String,
    pub ends_at_unix: i64,
}

/// The refusals that count as a wrong guess.
pub(crate) fn is_wrong_code(error: &PremiumShopError) -> bool {
    matches!(error, PremiumShopError::Conflict(code) if code.starts_with("code_"))
}

impl Database {
    async fn promotion_client(&self) -> Result<deadpool_postgres::Client, PremiumShopError> {
        self.pool
            .get()
            .await
            .map_err(|error| PremiumShopError::Database(error.to_string()))
    }

    /// Everything on sale now, for Dark Matter and for money.
    pub async fn player_sales(&self, user_id: i32) -> Result<Vec<RunningSale>, PremiumShopError> {
        let client = self.promotion_client().await?;
        let mut sales = running_sales(&**client, &SaleTarget::ALL).await?;
        let allowed = client.query("SELECT code FROM premium_items WHERE active
            AND paid_item_allowed((SELECT paid_boosts_policy(universe_id) FROM users WHERE id = $1), category)", &[&user_id]).await?;
        sales.retain(|sale| {
            sale.target != SaleTarget::Item
                || allowed.iter().any(|row| row.get::<_, &str>(0) == sale.code)
        });
        Ok(sales)
    }

    pub async fn current_sales(&self) -> Result<Vec<RunningSale>, PremiumShopError> {
        let client = self.promotion_client().await?;
        running_sales(&**client, &SaleTarget::ALL).await
    }

    /// Open codes that staff made public, with uses left.
    pub async fn public_promotions(&self) -> Result<Vec<PublicPromotion>, PremiumShopError> {
        let rows = self
            .promotion_client()
            .await?
            .query(
                "SELECT code, kind, area, percent, amount, currency::TEXT AS currency, items,
                        reward_code, description, EXTRACT(EPOCH FROM ends_at)::BIGINT AS ends
                 FROM promotion_codes AS promotion
                 WHERE is_public AND active AND starts_at <= clock_timestamp()
                   AND ends_at > clock_timestamp()
                   AND (max_uses IS NULL OR max_uses > (
                        SELECT COUNT(*) FROM shop_discount_uses
                        WHERE code_id = promotion.id AND state <> 'released'))
                 ORDER BY ends_at, id LIMIT 50",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| PublicPromotion {
                code: row.get("code"),
                kind: row.get("kind"),
                area: row.get("area"),
                percent: row.get("percent"),
                amount: row.get("amount"),
                currency: row.get("currency"),
                items: row.get("items"),
                reward: row.get("reward_code"),
                description: row.get("description"),
                ends_at_unix: row.get("ends"),
            })
            .collect())
    }

    /// Runs what needs a code, if the player has not tried too many wrong ones
    /// (COS-006). The attempt is counted before, in its own transaction, so
    /// guesses at the same moment cannot pass the limit; it is forgotten if
    /// the code was not the problem.
    pub(crate) async fn with_code_attempt<T, E>(
        &self,
        user_id: i32,
        work: impl std::future::Future<Output = Result<T, E>>,
        is_wrong: impl Fn(&E) -> bool,
    ) -> Result<T, E>
    where
        E: From<PremiumShopError>,
    {
        let attempt = self.admit_code_attempt(user_id).await?;
        let result = work.await;
        if !result.as_ref().is_err_and(is_wrong) {
            if let Err(error) = self.forget_code_attempt(attempt).await {
                // It only counts against the limit for an hour.
                tracing::warn!(%error, "an attempt with a promotion code stays counted");
            }
        }
        result
    }

    async fn admit_code_attempt(&self, user_id: i32) -> Result<i64, PremiumShopError> {
        let mut client = self.promotion_client().await?;
        let transaction = client.transaction().await?;
        transaction
            .query_opt(
                "SELECT id FROM users WHERE id = $1 FOR NO KEY UPDATE",
                &[&user_id],
            )
            .await?
            .ok_or(PremiumShopError::NotFound("player"))?;
        transaction
            .execute(
                "DELETE FROM promotion_attempts
                 WHERE user_id = $1 AND attempted_at < clock_timestamp() - INTERVAL '1 hour'",
                &[&user_id],
            )
            .await?;
        let attempt = transaction
            .query_opt(
                "INSERT INTO promotion_attempts (user_id)
                 SELECT $1 WHERE (SELECT COUNT(*) FROM promotion_attempts WHERE user_id = $1)
                     < (SELECT attempts_per_hour FROM promotion_settings)
                 RETURNING id",
                &[&user_id],
            )
            .await?;
        transaction.commit().await?;
        attempt
            .map(|row| row.get("id"))
            .ok_or(PremiumShopError::Conflict("too_many_attempts"))
    }

    async fn forget_code_attempt(&self, attempt: i64) -> Result<(), PremiumShopError> {
        self.promotion_client()
            .await?
            .execute("DELETE FROM promotion_attempts WHERE id = $1", &[&attempt])
            .await?;
        Ok(())
    }

    /// What a code would do for this player. Nothing is used.
    pub async fn check_promotion_code(
        &self,
        user_id: i32,
        code: &str,
    ) -> Result<Value, PremiumShopError> {
        let work = async {
            let mut client = self.promotion_client().await?;
            let transaction = client.transaction().await?;
            lock_buyer(&transaction, user_id).await?;
            let usable = usable_code(&transaction, user_id, code).await?;
            let mut answer = json!({
                "promoCode": normal_code(code),
                "endsAt": usable.ends_at_unix,
                "reward": null,
                "prices": [],
            });
            match &usable.kind {
                CodeKind::Cosmetic(code) => {
                    answer["reward"] = json!({ "type": "cosmetic", "code": code });
                }
                CodeKind::Booster(code) => {
                    answer["reward"] = json!({ "type": "booster", "code": code });
                }
                CodeKind::DarkMatter(amount) => {
                    answer["reward"] = json!({ "type": "dark_matter", "amount": amount });
                }
                CodeKind::Discount { .. } => {
                    answer["prices"] = lowered_prices(&transaction, user_id, &usable).await?;
                }
            }
            // Dropping the transaction gives the lock back.
            Ok(answer)
        };
        self.with_code_attempt(user_id, work, is_wrong_code).await
    }

    /// Takes what a code gives: a cosmetic, a booster or Dark Matter. The same
    /// `command_id` again returns the first answer.
    pub async fn redeem_promotion_code(
        &self,
        user_id: i32,
        command_id: &str,
        code: &str,
    ) -> Result<Value, PremiumShopError> {
        if !(8..=64).contains(&command_id.len()) || !command_id.is_ascii() {
            return Err(PremiumShopError::Invalid("command_id"));
        }
        self.with_code_attempt(
            user_id,
            self.redeem(user_id, command_id, code),
            is_wrong_code,
        )
        .await
    }

    async fn redeem(
        &self,
        user_id: i32,
        command_id: &str,
        code: &str,
    ) -> Result<Value, PremiumShopError> {
        let mut client = self.promotion_client().await?;
        let transaction = client.transaction().await?;
        lock_buyer(&transaction, user_id).await?;
        if let Some(before) = transaction
            .query_opt(
                "SELECT promotion.code, taken.answer FROM shop_discount_uses AS taken
                 JOIN promotion_codes AS promotion ON promotion.id = taken.code_id
                 WHERE taken.user_id = $1 AND taken.command_id = $2",
                &[&user_id, &command_id],
            )
            .await?
        {
            return if Some(before.get::<_, String>("code")) == normal_code(code) {
                Ok(before.get("answer"))
            } else {
                Err(PremiumShopError::Conflict("command_id_reused"))
            };
        }
        let usable = usable_code(&transaction, user_id, code).await?;
        refuse_own_price(&transaction, user_id, "code", &usable.code).await?;
        let use_id: i64 = transaction
            .query_one(
                "INSERT INTO shop_discount_uses (user_id, code_id, command_id, state)
                 VALUES ($1, $2, $3, 'used') RETURNING id",
                &[&user_id, &usable.id, &command_id],
            )
            .await?
            .get("id");
        let reference = use_id.to_string();
        let mut answer = json!({ "promoCode": normal_code(code) });
        match &usable.kind {
            CodeKind::Discount { .. } => {
                return Err(PremiumShopError::Conflict("discount_needs_a_purchase"));
            }
            CodeKind::Cosmetic(code) => {
                if !give_cosmetic(&transaction, user_id, code, "promotion", &reference).await? {
                    return Err(PremiumShopError::Conflict("already_owned"));
                }
                answer["reward"] = json!({ "type": "cosmetic", "code": code });
            }
            CodeKind::Booster(code) => {
                let item = effect_item(&transaction, code).await?;
                let ends_at = start_effect(&transaction, user_id, None, &item).await?;
                answer["reward"] = json!({ "type": "booster", "code": code, "endsAt": ends_at });
            }
            CodeKind::DarkMatter(amount) => {
                post_dark_matter(
                    &transaction,
                    0,
                    user_id,
                    i64::from(*amount),
                    "promotion",
                    &reference,
                )
                .await
                .map_err(PremiumShopError::Database)?;
                answer["reward"] = json!({ "type": "dark_matter", "amount": amount });
            }
        }
        transaction
            .execute(
                "UPDATE shop_discount_uses SET answer = $2 WHERE id = $1",
                &[&use_id, &answer],
            )
            .await?;
        transaction.commit().await?;
        Ok(answer)
    }

    /// [`Database::buy_premium_item`] with a promotion code. `input.price` is
    /// the price with the code.
    pub async fn buy_premium_item_with_code(
        &self,
        user_id: i32,
        input: &PremiumPurchaseInput,
        code: Option<&str>,
    ) -> Result<Value, PremiumShopError> {
        let work = self.purchase_premium_item(user_id, input, code);
        match code {
            None => work.await,
            Some(_) => self.with_code_attempt(user_id, work, is_wrong_code).await,
        }
    }
}

/// Requests of one player follow one another. Only accounts with a verified
/// address go on.
pub(crate) async fn lock_buyer(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<(), PremiumShopError> {
    transaction
        .query_opt(
            "SELECT id FROM users WHERE id = $1 FOR NO KEY UPDATE",
            &[&user_id],
        )
        .await?
        .ok_or(PremiumShopError::NotFound("player"))?;
    if email_is_verified(transaction, user_id).await? {
        Ok(())
    } else {
        Err(PremiumShopError::EmailUnverified)
    }
}

/// A booster or officer that is on sale, to be given away.
pub(crate) async fn effect_item(
    transaction: &Transaction<'_>,
    code: &str,
) -> Result<PremiumItem, PremiumShopError> {
    let item = transaction
        .query_opt(
            &format!("SELECT {ITEM_COLUMNS} FROM premium_items WHERE code = $1 AND active"),
            &[&code],
        )
        .await?
        .ok_or(PremiumShopError::NotFound("item"))
        .and_then(|row| PremiumItem::read(&row))?;
    if item.category == PremiumCategory::ResourcePack {
        return Err(PremiumShopError::NotFound("item"));
    }
    Ok(item)
}

/// Everything that the code makes cheaper, with the price that counts.
async fn lowered_prices(
    transaction: &Transaction<'_>,
    user_id: i32,
    code: &UsableCode,
) -> Result<Value, PremiumShopError> {
    let sales = running_sales(transaction, &SaleTarget::ALL).await?;
    let rows = transaction
        .query(
            "SELECT 'item' AS target, code, NULL::TEXT AS currency, price::BIGINT AS price
             FROM premium_items WHERE active AND paid_item_allowed(
                 (SELECT paid_boosts_policy(universe_id) FROM users WHERE id = $1), category)
             UNION ALL
             SELECT 'cosmetic', code, NULL, price FROM cosmetics
             WHERE active AND price IS NOT NULL
             UNION ALL
             SELECT 'pack', pack.code, price.currency::TEXT, price.amount_minor
             FROM payment_packs AS pack JOIN payment_pack_prices AS price
               ON price.pack_code = pack.code
             WHERE pack.active
             ORDER BY 1, 2, 3",
            &[&user_id],
        )
        .await?;
    let mut prices = Vec::new();
    for row in &rows {
        let item: String = row.get("code");
        let currency: Option<String> = row.get("currency");
        let priced = Priced {
            target: SaleTarget::parse(row.get("target"))
                .ok_or_else(|| PremiumShopError::Database("an unknown target".to_string()))?,
            code: &item,
            currency: currency.as_deref(),
            regular: row.get("price"),
        };
        let Some(with_code) = code.price(priced) else {
            continue;
        };
        let sale = sales
            .iter()
            .find(|sale| {
                sale.target == priced.target && sale.code == item && sale.currency == currency
            })
            .map(|sale| sale.price)
            .filter(|sale| *sale <= with_code);
        prices.push(json!({
            "type": priced.target.key(),
            "code": item,
            "currency": currency,
            "regularPrice": priced.regular,
            "price": sale.unwrap_or(with_code),
            "by": if sale.is_some() { "sale" } else { "code" },
        }));
    }
    Ok(prices.into())
}

/// Undoes what a purchase gave beside the thing itself: its Matrix points, the
/// use of a code or sale price, and a cosmetic (COS-011). The price is up to
/// the caller. Locks the player.
pub(crate) async fn undo_purchase(
    transaction: &Transaction<'_>,
    user_id: i32,
    purchase_id: i64,
) -> Result<(), PremiumShopError> {
    transaction
        .query(
            "SELECT id FROM users WHERE id = $1 FOR NO KEY UPDATE",
            &[&user_id],
        )
        .await?;
    transaction
        .execute(
            "UPDATE shop_discount_uses SET state = 'released', updated_at = now()
             WHERE purchase_id = $1",
            &[&purchase_id],
        )
        .await?;
    transaction
        .execute(
            "DELETE FROM player_cosmetics
             WHERE user_id = $1 AND source = 'purchase' AND reference = $2",
            &[&user_id, &purchase_id.to_string()],
        )
        .await?;
    let points: i32 = transaction
        .query_one(
            "UPDATE premium_purchases AS bought SET matrix_points = 0
             FROM (SELECT id, matrix_points FROM premium_purchases WHERE id = $1 FOR UPDATE) AS old
             WHERE bought.id = old.id RETURNING old.matrix_points",
            &[&purchase_id],
        )
        .await?
        .get(0);
    crate::cosmetics::take_purchase_points(transaction, user_id, i64::from(points)).await
}
