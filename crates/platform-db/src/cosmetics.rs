//! Cosmetics and the Matrix (COS-001 to COS-003, COS-009 to COS-011).
//!
//! A cosmetic is a row that says how something looks. Nothing here touches
//! production, combat or any other rule of the game.

mod matrix;

use serde_json::{json, Value};
use tokio_postgres::{Row, Transaction};

pub use matrix::*;
pub(crate) use matrix::{add_purchase_points, take_purchase_points};

use crate::premium::{dark_matter_price, pay};
use crate::promotions::{
    is_wrong_code, lock_buyer, quote, record_use, running_sales, Priced, SaleTarget, UsedFor,
};
use crate::{Database, PremiumShopError, RunningSale};

/// The kinds, of which a player wears one each.
pub const COSMETIC_KINDS: [&str; 9] = [
    "ship_skin",
    "building_skin",
    "theme",
    "decoration",
    "badge",
    "avatar",
    "fleet_beam",
    "defense_beam",
    "dome_shield",
];
pub const COSMETIC_RARITIES: [&str; 4] = ["common", "rare", "epic", "legendary"];
/// Players that one request can ask about.
pub const MOST_WORN_AT_ONCE: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cosmetic {
    pub code: String,
    pub kind: String,
    pub rarity: String,
    pub name: String,
    pub description: String,
    /// The look in the site's own style sheet.
    pub style: String,
    /// The ship or building it is for. `None`: all.
    pub target: Option<String>,
    /// Dark Matter. `None`: not sold.
    pub price: Option<i32>,
    /// The Matrix level that a buyer needs.
    pub matrix_level: Option<i32>,
    pub active: bool,
    pub stock_limit: Option<i32>,
    pub stock_used: i64,
}

pub(crate) const COSMETIC_COLUMNS: &str = "cosmetics.code, cosmetics.kind, cosmetics.rarity,
    cosmetics.name, cosmetics.description, cosmetics.style, cosmetics.target, cosmetics.price,
    cosmetics.matrix_level, cosmetics.active, cosmetics.stock_limit, cosmetics.stock_used";

impl Cosmetic {
    pub(crate) fn read(row: &Row) -> Self {
        Self {
            code: row.get("code"),
            kind: row.get("kind"),
            rarity: row.get("rarity"),
            name: row.get("name"),
            description: row.get("description"),
            style: row.get("style"),
            target: row.get("target"),
            price: row.get("price"),
            matrix_level: row.get("matrix_level"),
            active: row.get("active"),
            stock_limit: row.get("stock_limit"),
            stock_used: row.get("stock_used"),
        }
    }

    fn with_edition(row: &Row) -> Self {
        let mut cosmetic = Cosmetic::read(row);
        // Display whichever supply runs out first. Grants consume global
        // stock only, while paid editions apply within one universe.
        let cap: i32 = row.get("cap");
        let sold: i64 = row.get("sold");
        if cosmetic.price.is_some()
            && cap > 0
            && cosmetic.stock_limit.is_none_or(|global| {
                i64::from(cap) - sold < i64::from(global) - cosmetic.stock_used
            })
        {
            cosmetic.stock_limit = Some(cap);
            cosmetic.stock_used = sold;
        }
        cosmetic
    }

    pub fn as_json(&self) -> Value {
        let mut item = self.snapshot();
        // Unlimited editions do not publish sales counts.
        item["stockUsed"] = self.stock_limit.map(|_| self.stock_used).into();
        item["stockRemaining"] = self
            .stock_limit
            .map(|cap| (i64::from(cap) - self.stock_used).max(0))
            .into();
        item
    }

    /// Keep volatile counts out of receipts and staff approval comparisons.
    pub(crate) fn snapshot(&self) -> Value {
        json!({
            "code": self.code,
            "kind": self.kind,
            "rarity": self.rarity,
            "name": self.name,
            "description": self.description,
            "style": self.style,
            "target": self.target,
            "price": self.price,
            "matrixLevel": self.matrix_level,
            "stockLimit": self.stock_limit,
        })
    }
}

/// A cosmetic as one player sees it in the shop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CosmeticOffer {
    /// With the price of now.
    pub cosmetic: Cosmetic,
    pub sale: Option<RunningSale>,
    pub owned: bool,
    /// Whether the player has the Matrix level for it.
    pub unlocked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedCosmetic {
    pub cosmetic: Cosmetic,
    pub source: String,
    pub worn: bool,
    pub obtained_at_unix: i64,
}

/// What another player sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WornCosmetic {
    pub user_id: i32,
    pub code: String,
    pub kind: String,
    pub rarity: String,
    pub name: String,
    pub style: String,
    pub target: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CosmeticPurchaseInput {
    /// The same id again returns the first answer and takes nothing.
    pub command_id: String,
    pub code: String,
    /// The price that the player saw.
    pub price: i32,
    pub promo_code: Option<String>,
}

/// Only active, in-season offers available at this player's Matrix level.
pub(crate) async fn shop_cosmetic(
    transaction: &Transaction<'_>,
    user_id: i32,
    code: &str,
) -> Result<(Cosmetic, i32), PremiumShopError> {
    let cosmetic = transaction
        .query_opt(
            &format!(
                "SELECT {COSMETIC_COLUMNS} FROM cosmetics
                 WHERE code = $1 AND active AND portrait_available(code) FOR NO KEY UPDATE"
            ),
            &[&code],
        )
        .await?
        .as_ref()
        .map(Cosmetic::read)
        .ok_or(PremiumShopError::NotFound("cosmetic"))?;
    let regular = cosmetic
        .price
        .ok_or(PremiumShopError::NotFound("cosmetic"))?;
    if let Some(needed) = cosmetic.matrix_level {
        if matrix_level(transaction, user_id).await? < needed {
            return Err(PremiumShopError::Conflict("matrix_level_too_low"));
        }
    }
    Ok((cosmetic, regular))
}

/// Makes a player the owner. `false` if they are already.
pub(crate) async fn give_cosmetic(
    transaction: &Transaction<'_>,
    user_id: i32,
    code: &str,
    source: &str,
    reference: &str,
) -> Result<bool, PremiumShopError> {
    // Keep the lock until insertion so all grant paths can report sold out
    // without aborting a transaction (season awards also pay Dark Matter).
    let sold_out: bool = transaction
        .query_opt(
            "SELECT stock_limit IS NOT NULL AND stock_used >= stock_limit
             FROM cosmetics WHERE code = $1 FOR NO KEY UPDATE",
            &[&code],
        )
        .await?
        .ok_or(PremiumShopError::NotFound("cosmetic"))?
        .get(0);
    if sold_out {
        if transaction
            .query_opt(
                "SELECT 1 FROM player_cosmetics WHERE user_id = $1 AND cosmetic_code = $2",
                &[&user_id, &code],
            )
            .await?
            .is_some()
        {
            return Ok(false);
        }
        return Err(PremiumShopError::Conflict("cosmetic_sold_out"));
    }
    let given = transaction
        .execute(
            "INSERT INTO player_cosmetics (user_id, cosmetic_code, kind, source, reference)
             SELECT $1, code, kind, $3, $4 FROM cosmetics WHERE code = $2
             ON CONFLICT (user_id, cosmetic_code) DO NOTHING",
            &[&user_id, &code, &source, &reference],
        )
        .await?;
    Ok(given == 1)
}

/// Shop and appearance settings must apply the same rule to paid themes.
pub(crate) async fn wearable_kind(
    transaction: &Transaction<'_>,
    user_id: i32,
    code: &str,
) -> Result<Option<String>, PremiumShopError> {
    let Some(owned) = transaction.query_opt(
        "SELECT owned.kind, (owned.source = 'purchase' OR cosmetic.price IS NOT NULL) AS paid
         FROM player_cosmetics AS owned JOIN cosmetics AS cosmetic ON cosmetic.code = owned.cosmetic_code
         WHERE owned.user_id = $1 AND owned.cosmetic_code = $2 FOR SHARE OF cosmetic",
        &[&user_id, &code],
    ).await? else { return Ok(None); };
    if owned.get::<_, bool>("paid") {
        crate::premium::require_purchase_factor(transaction, user_id).await?;
    }
    Ok(Some(owned.get("kind")))
}

impl Database {
    pub(crate) async fn cosmetic_client(
        &self,
    ) -> Result<deadpool_postgres::Client, PremiumShopError> {
        self.pool
            .get()
            .await
            .map_err(|error| PremiumShopError::Database(error.to_string()))
    }

    /// Everything that can be bought, for this player.
    pub async fn cosmetic_shop(
        &self,
        user_id: i32,
    ) -> Result<Vec<CosmeticOffer>, PremiumShopError> {
        let client = self.cosmetic_client().await?;
        let sales = running_sales(&**client, &[SaleTarget::Cosmetic]).await?;
        let level = matrix_level(&**client, user_id).await?;
        let rows = client
            .query(
                &format!(
                    "SELECT {COSMETIC_COLUMNS}, owned.user_id IS NOT NULL AS owned,
                            edition.cap, edition.sold
                     FROM cosmetics
                     CROSS JOIN LATERAL cosmetic_edition($1, cosmetics.code, cosmetics.rarity) edition
                     LEFT JOIN player_cosmetics AS owned
                       ON owned.cosmetic_code = cosmetics.code AND owned.user_id = $1
                     WHERE cosmetics.active AND cosmetics.price IS NOT NULL
                       AND portrait_available(cosmetics.code)
                     ORDER BY cosmetics.position, cosmetics.code"
                ),
                &[&user_id],
            )
            .await?;
        rows.iter()
            .map(|row| {
                let mut cosmetic = Cosmetic::with_edition(row);
                let sale = sales
                    .iter()
                    .find(|sale| sale.code == cosmetic.code)
                    .cloned();
                if let Some(sale) = &sale {
                    cosmetic.price = Some(dark_matter_price(sale.price)?);
                }
                Ok(CosmeticOffer {
                    sale,
                    owned: row.get("owned"),
                    unlocked: cosmetic.matrix_level.is_none_or(|needed| level >= needed),
                    cosmetic,
                })
            })
            .collect()
    }

    pub async fn owned_cosmetics(
        &self,
        user_id: i32,
    ) -> Result<Vec<OwnedCosmetic>, PremiumShopError> {
        let rows = self
            .cosmetic_client()
            .await?
            .query(
                &format!(
                    "SELECT {COSMETIC_COLUMNS}, owned.source, owned.worn, edition.cap, edition.sold,
                            EXTRACT(EPOCH FROM owned.obtained_at)::BIGINT AS obtained
                     FROM player_cosmetics AS owned
                     JOIN cosmetics ON cosmetics.code = owned.cosmetic_code
                     CROSS JOIN LATERAL cosmetic_edition($1, cosmetics.code, cosmetics.rarity) edition
                     WHERE owned.user_id = $1
                     ORDER BY cosmetics.position, cosmetics.code"
                ),
                &[&user_id],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| OwnedCosmetic {
                cosmetic: Cosmetic::with_edition(row),
                source: row.get("source"),
                worn: row.get("worn"),
                obtained_at_unix: row.get("obtained"),
            })
            .collect())
    }

    /// Puts on what the player owns, instead of another one of the same kind.
    pub async fn wear_cosmetic(&self, user_id: i32, code: &str) -> Result<(), PremiumShopError> {
        let mut client = self.cosmetic_client().await?;
        let transaction = client.transaction().await?;
        lock_player(&transaction, user_id).await?;
        let kind = wearable_kind(&transaction, user_id, code)
            .await?
            .ok_or(PremiumShopError::NotFound("cosmetic"))?;
        // First off, then on: only one row of a kind may be worn at any moment.
        transaction
            .execute(
                "UPDATE player_cosmetics SET worn = FALSE
                 WHERE user_id = $1 AND kind = $2 AND worn AND cosmetic_code <> $3",
                &[&user_id, &kind, &code],
            )
            .await?;
        transaction
            .execute(
                "UPDATE player_cosmetics SET worn = TRUE, light_variant = FALSE
                 WHERE user_id = $1 AND cosmetic_code = $2 AND (NOT worn OR light_variant)",
                &[&user_id, &code],
            )
            .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Takes off whatever of this kind is worn.
    pub async fn take_off_cosmetic(
        &self,
        user_id: i32,
        kind: &str,
    ) -> Result<(), PremiumShopError> {
        if !COSMETIC_KINDS.contains(&kind) {
            return Err(PremiumShopError::Invalid("kind"));
        }
        self.cosmetic_client()
            .await?
            .execute(
                "UPDATE player_cosmetics SET worn = FALSE
                 WHERE user_id = $1 AND kind = $2 AND worn",
                &[&user_id, &kind],
            )
            .await?;
        Ok(())
    }

    /// What these players wear, for a player of the same universe. Numbers of
    /// other universes and of erased accounts give nothing.
    pub async fn worn_cosmetics(
        &self,
        viewer: i32,
        players: &[i32],
    ) -> Result<Vec<WornCosmetic>, PremiumShopError> {
        if players.len() > MOST_WORN_AT_ONCE {
            return Err(PremiumShopError::Invalid("players"));
        }
        let rows = self
            .cosmetic_client()
            .await?
            .query(
                "SELECT owned.user_id, cosmetics.code, cosmetics.kind, cosmetics.rarity,
                        cosmetics.name, cosmetics.style, cosmetics.target
                 FROM player_cosmetics AS owned
                 JOIN cosmetics ON cosmetics.code = owned.cosmetic_code
                 JOIN users AS player ON player.id = owned.user_id
                 JOIN users AS viewer ON viewer.id = $1
                      AND viewer.universe_id = player.universe_id
                 WHERE owned.user_id = ANY($2) AND owned.worn
                   AND player.privacy_erased_at IS NULL
                 ORDER BY owned.user_id, cosmetics.kind",
                &[&viewer, &players],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| WornCosmetic {
                user_id: row.get("user_id"),
                code: row.get("code"),
                kind: row.get("kind"),
                rarity: row.get("rarity"),
                name: row.get("name"),
                style: row.get("style"),
                target: row.get("target"),
            })
            .collect())
    }

    /// Buys a cosmetic for Dark Matter. A purchase that is refused costs
    /// nothing.
    pub async fn buy_cosmetic(
        &self,
        user_id: i32,
        input: &CosmeticPurchaseInput,
    ) -> Result<Value, PremiumShopError> {
        let work = self.purchase_cosmetic(user_id, input);
        match &input.promo_code {
            None => work.await,
            Some(_) => self.with_code_attempt(user_id, work, is_wrong_code).await,
        }
    }

    async fn purchase_cosmetic(
        &self,
        user_id: i32,
        input: &CosmeticPurchaseInput,
    ) -> Result<Value, PremiumShopError> {
        if !(8..=64).contains(&input.command_id.len()) || !input.command_id.is_ascii() {
            return Err(PremiumShopError::Invalid("command_id"));
        }
        let mut client = self.cosmetic_client().await?;
        let transaction = client.transaction().await?;
        lock_buyer(&transaction, user_id).await?;
        if let Some(before) = transaction
            .query_opt(
                "SELECT item_code, answer FROM premium_purchases
                 WHERE user_id = $1 AND command_id = $2",
                &[&user_id, &input.command_id],
            )
            .await?
        {
            return if before.get::<_, String>("item_code") == input.code
                && before.get::<_, Value>("answer").get("quoteId").is_none()
            {
                Ok(before.get("answer"))
            } else {
                Err(PremiumShopError::Conflict("command_id_reused"))
            };
        }
        let (cosmetic, regular) = shop_cosmetic(&transaction, user_id, &input.code).await?;
        // Before the code: it is not at fault, and no attempt is lost.
        let owned = transaction
            .query_opt(
                "SELECT 1 FROM player_cosmetics WHERE user_id = $1 AND cosmetic_code = $2",
                &[&user_id, &cosmetic.code],
            )
            .await?;
        if owned.is_some() {
            return Err(PremiumShopError::Conflict("already_owned"));
        }
        // This statement needs a fresh snapshot after shop_cosmetic has
        // acquired the row lock. A concurrent last-copy purchase may just
        // have committed. Awards do not pass through this purchase-only gate.
        let sold_out: bool = transaction
            .query_one(
                "SELECT cap > 0 AND sold >= cap FROM cosmetic_edition($1,$2,$3)",
                &[&user_id, &cosmetic.code, &cosmetic.rarity],
            )
            .await?
            .get(0);
        if sold_out {
            return Err(PremiumShopError::Conflict("cosmetic_sold_out"));
        }
        let priced = Priced {
            target: SaleTarget::Cosmetic,
            code: &cosmetic.code,
            currency: None,
            regular: regular.into(),
        };
        let quote = quote(&transaction, user_id, priced, input.promo_code.as_deref()).await?;
        if quote.price != i64::from(input.price) {
            return Err(PremiumShopError::Conflict("price_changed"));
        }
        let mut item = cosmetic.snapshot();
        item["category"] = "cosmetic".into();
        let purchase_id: i64 = transaction
            .query_one(
                "INSERT INTO premium_purchases
                    (user_id, command_id, item_code, item, price, regular_price)
                 VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
                &[
                    &user_id,
                    &input.command_id,
                    &cosmetic.code,
                    &item,
                    &input.price,
                    &regular,
                ],
            )
            .await?
            .get("id");
        let reference = purchase_id.to_string();
        if !give_cosmetic(
            &transaction,
            user_id,
            &cosmetic.code,
            "purchase",
            &reference,
        )
        .await?
        {
            return Err(PremiumShopError::Conflict("already_owned"));
        }
        let balance = pay(&transaction, user_id, input.price, "shop", &reference).await?;
        record_use(
            &transaction,
            user_id,
            &quote,
            UsedFor::Purchase(purchase_id),
        )
        .await?;
        add_purchase_points(&transaction, user_id, purchase_id, input.price).await?;
        let answer = json!({
            "purchaseId": purchase_id,
            "item": item,
            "paid": input.price,
            "balance": balance,
        });
        transaction
            .execute(
                "UPDATE premium_purchases SET answer = $2 WHERE id = $1",
                &[&purchase_id, &answer],
            )
            .await?;
        transaction.commit().await?;
        Ok(answer)
    }
}

/// What one player does at the same moment happens one after another.
pub(crate) async fn lock_player(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<(), PremiumShopError> {
    transaction
        .query_opt(
            "SELECT id FROM users WHERE id = $1 FOR NO KEY UPDATE",
            &[&user_id],
        )
        .await?
        .map(|_| ())
        .ok_or(PremiumShopError::NotFound("player"))
}
