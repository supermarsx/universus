//! Dark Matter and what it buys.
//!
//! The balance changes only by an entry in `dark_matter_ledger`; the database
//! refuses anything else (step 164). Everybody who gives Dark Matter calls
//! [`post_dark_matter`], and only [`spend_dark_matter`] checks the funds.
//!
//! Boosters and officers are kept as bought in `premium_effects`. What acts on
//! production and working time is worked out from them into
//! `gameplay_modifiers`, for its whole time, at the moment of the purchase. So
//! an effect ends when it should although nobody signs in, and never acts on
//! the time before it was bought (ECO-008).

mod flex_shop;
pub use flex_shop::{CustomConfirmation, CustomOrder, FlexShop};
use std::collections::BTreeMap;
use std::fmt;

use game_premium::{strongest, Boost};
use serde_json::{json, Value};
use tokio_postgres::types::Json;
use tokio_postgres::{GenericClient, Row, Transaction};

use crate::cosmetics::add_purchase_points;
use crate::fleet::types::UNIVERSE_NOT_ONLINE;
use crate::gameplay::queue::add_resources;
use crate::gameplay::settle::lock_planet;
use crate::gameplay::site::Site;
use crate::gameplay::ModifierEffect;
use crate::gameplay::{describe_db_error, GameplayWriteError};
use crate::promotions::{
    quote, record_use, running_sales, undo_purchase, Priced, SaleTarget, UsedFor,
};
use crate::{
    email_is_verified, notify, player_has_blocked, universe_flight_settings, BlockArea, Database,
    DbResult, MergeAnnouncement, NotificationInput, NotifyError, RunningSale, UniverseFlightError,
    UniversePlayAccess,
};

pub const PURCHASE_2FA_REQUIRED: &str = "purchase_2fa_required";

tokio::task_local! {
    static PURCHASE_SESSION: Option<String>;
}

/// Attach only the authenticated player's session. Jobs and other callers
/// without a session cannot make purchases when the policy is enabled.
pub async fn with_purchase_session<T>(
    sid: Option<String>,
    work: impl std::future::Future<Output = T>,
) -> T {
    PURCHASE_SESSION.scope(sid, work).await
}

// Lock the policy and proof until the purchase commits. A session must
// have proved the current enrollment, not one that has since been replaced.
async fn purchase_policy<C: GenericClient + Sync>(
    client: &C,
    user_id: i32,
) -> Result<(bool, bool), PremiumShopError> {
    let sid = PURCHASE_SESSION.try_with(Clone::clone).ok().flatten();
    let row = client
        .query_one(
            "SELECT current_value::boolean AS required,
                CASE WHEN current_value::boolean THEN NOT EXISTS (
                    SELECT 1 FROM auth_sessions AS s
                    JOIN auth_second_factors AS f ON f.user_id = s.user_id
                    JOIN users AS u ON u.id = s.user_id AND s.universe_id = u.universe_id
                                   AND s.auth_epoch_at_issue = u.auth_epoch
                    WHERE s.user_id = $1 AND s.session_id = $2
                      AND NOT s.staff_site AND s.revoked_at IS NULL
                      AND s.expires_at > clock_timestamp()
                      AND s.second_factor_at >= f.confirmed_at
                    FOR SHARE OF s, f
                ) ELSE FALSE END AS unmet
         FROM config_parameters WHERE parameter_key = 'auth.require_2fa_for_purchases'
           AND retired_at IS NULL FOR SHARE",
            &[&user_id, &sid],
        )
        .await?;
    Ok((row.get("required"), row.get("unmet")))
}

pub(crate) async fn require_purchase_factor(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<(), PremiumShopError> {
    if purchase_policy(transaction, user_id).await?.1 {
        return Err(PremiumShopError::Conflict(PURCHASE_2FA_REQUIRED));
    }
    Ok(())
}

/// How long a gift waits for its receiver.
pub const GIFT_DAYS: i32 = 14;
/// Gifts that one player may have waiting.
const OPEN_GIFTS: i64 = 10;
/// An effect cannot be extended further than this.
const LONGEST_EFFECT_DAYS: i64 = 365;
const HOUR_MICROS: i64 = 3_600_000_000;

const NOW_MICROS: &str = "(EXTRACT(EPOCH FROM clock_timestamp()) * 1000000)::BIGINT";

// ---------------------------------------------------------------------------
// The ledger
// ---------------------------------------------------------------------------

/// Gives or takes Dark Matter and records why, in one step. The same `reason`
/// and `reference` again changes nothing and returns `false`.
///
/// `reason` is a short key such as `achievement`; `reference` says which one.
/// The balance may become negative. To take what a player pays, use
/// [`spend_dark_matter`].
///
/// The entry goes to the universe where the player is, which can differ from
/// `universe_id` while universes merge.
pub async fn post_dark_matter(
    transaction: &Transaction<'_>,
    _universe_id: i64,
    user_id: i32,
    amount: i64,
    reason: &str,
    reference: &str,
) -> DbResult<bool> {
    let entry = NewEntry {
        user_id,
        amount: i32::try_from(amount).map_err(|_| "Dark Matter out of range".to_string())?,
        kind: reason,
        reference: Some(reference),
        note: None,
        staff_id: None,
    };
    post_entry(transaction, &entry)
        .await
        .map(|posted| posted.is_some())
        .map_err(|error| describe_db_error(&error))
}

pub(crate) struct NewEntry<'a> {
    pub user_id: i32,
    pub amount: i32,
    pub kind: &'a str,
    pub reference: Option<&'a str>,
    pub note: Option<&'a str>,
    pub staff_id: Option<i32>,
}

pub(crate) struct PostedEntry {
    pub id: i64,
    pub balance: i32,
}

/// `None` if this entry exists already. Triggers of step 164 lock the player
/// and change the balance.
pub(crate) async fn post_entry(
    transaction: &Transaction<'_>,
    entry: &NewEntry<'_>,
) -> Result<Option<PostedEntry>, tokio_postgres::Error> {
    transaction
        .query_opt(
            // The trigger replaces the universe and the balance.
            "INSERT INTO dark_matter_ledger
                (universe_id, user_id, amount, balance_after, kind, reason, reference, staff_id)
             SELECT universe_id, id, $2, 0, $3, $4, $5, $6 FROM users WHERE id = $1
             ON CONFLICT (user_id, kind, reference) WHERE reference IS NOT NULL DO NOTHING
             RETURNING id, balance_after",
            &[
                &entry.user_id,
                &entry.amount,
                &entry.kind,
                &entry.note,
                &entry.reference,
                &entry.staff_id,
            ],
        )
        .await
        .map(|row| {
            row.map(|row| PostedEntry {
                id: row.get("id"),
                balance: row.get("balance_after"),
            })
        })
}

/// Takes `price` from a player who has that much, and returns what is left.
/// Two purchases at the same moment wait for each other here (PAY-010).
pub async fn spend_dark_matter(
    transaction: &Transaction<'_>,
    user_id: i32,
    price: i32,
    reason: &str,
    reference: &str,
) -> Result<i32, PremiumShopError> {
    if price <= 0 {
        return Err(PremiumShopError::Invalid("price"));
    }
    require_purchase_factor(transaction, user_id).await?;
    let balance: i32 = transaction
        .query_opt(
            "SELECT dark_matter FROM users WHERE id = $1 FOR NO KEY UPDATE",
            &[&user_id],
        )
        .await?
        .ok_or(PremiumShopError::NotFound("player"))?
        .get("dark_matter");
    if balance < price {
        return Err(PremiumShopError::InsufficientFunds { balance, price });
    }
    let entry = NewEntry {
        user_id,
        amount: -price,
        kind: reason,
        reference: Some(reference),
        note: None,
        staff_id: None,
    };
    match post_entry(transaction, &entry).await? {
        Some(posted) => Ok(posted.balance),
        None => Err(PremiumShopError::Conflict("already_paid")),
    }
}

/// [`spend_dark_matter`], except that something free takes nothing.
pub(crate) async fn pay(
    transaction: &Transaction<'_>,
    user_id: i32,
    price: i32,
    reason: &str,
    reference: &str,
) -> Result<i32, PremiumShopError> {
    if price != 0 {
        return spend_dark_matter(transaction, user_id, price, reason, reference).await;
    }
    require_purchase_factor(transaction, user_id).await?;
    Ok(transaction
        .query_one("SELECT dark_matter FROM users WHERE id = $1", &[&user_id])
        .await?
        .get("dark_matter"))
}

/// Prices are kept as 64-bit numbers together with those in money.
pub(crate) fn dark_matter_price(price: i64) -> Result<i32, PremiumShopError> {
    i32::try_from(price).map_err(|_| PremiumShopError::Database(format!("a price of {price}")))
}

/// Where Dark Matter of this kind of entry came from (PAY-007).
fn origin(kind: &str, amount: i32) -> &'static str {
    match kind {
        "purchase" | "purchase_refund" | "purchase_dispute" => "bought",
        "shop" | "shop_refund" | "gift_sent" | "gift_returned" => "spent",
        "staff_adjustment" => "adjusted",
        "opening" => "opening",
        _ if amount < 0 => "spent",
        _ => "earned",
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DarkMatterEntry {
    pub id: i64,
    pub amount: i32,
    pub balance_after: i32,
    pub kind: String,
    /// bought, earned, spent, adjusted or opening.
    pub origin: &'static str,
    pub reference: Option<String>,
    pub created_at_unix: i64,
}

// ---------------------------------------------------------------------------
// The shop
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum PremiumShopError {
    Invalid(&'static str),
    NotFound(&'static str),
    /// Only accounts with a verified address buy (IDN-005).
    EmailUnverified,
    InsufficientFunds {
        balance: i32,
        price: i32,
    },
    /// Refused because of the state of something. Nothing was paid.
    Conflict(&'static str),
    /// A merge of the universe is announced: nothing is delivered to planets.
    UniverseMerging(Box<MergeAnnouncement>),
    /// The universe left play after the request was let in.
    UniverseNotOnline(Box<UniversePlayAccess>),
    Database(String),
}

impl fmt::Display for PremiumShopError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(what) => write!(f, "invalid: {what}"),
            Self::NotFound(what) => write!(f, "not found: {what}"),
            Self::EmailUnverified => f.write_str("the email address is not verified"),
            Self::InsufficientFunds { balance, price } => {
                write!(f, "{price} Dark Matter needed, {balance} available")
            }
            Self::Conflict(why) => f.write_str(why),
            Self::UniverseNotOnline(_) => f.write_str(UNIVERSE_NOT_ONLINE),
            Self::UniverseMerging(_) => {
                f.write_str("This universe will be merged soon. Nothing is delivered to planets")
            }
            Self::Database(error) => write!(f, "database error: {error}"),
        }
    }
}

impl std::error::Error for PremiumShopError {}

impl From<tokio_postgres::Error> for PremiumShopError {
    fn from(error: tokio_postgres::Error) -> Self {
        Self::Database(describe_db_error(&error))
    }
}

impl From<GameplayWriteError> for PremiumShopError {
    fn from(error: GameplayWriteError) -> Self {
        match error {
            GameplayWriteError::NotFound => Self::NotFound("planet"),
            GameplayWriteError::Retryable(error) | GameplayWriteError::Database(error) => {
                Self::Database(error)
            }
            error => Self::Database(format!("{error:?}")),
        }
    }
}

impl From<NotifyError> for PremiumShopError {
    fn from(error: NotifyError) -> Self {
        Self::Database(error.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PremiumCategory {
    Booster,
    Officer,
    ResourcePack,
}

async fn ensure_allowed(
    transaction: &tokio_postgres::Transaction<'_>,
    players: &[i32],
    category: PremiumCategory,
) -> Result<(), PremiumShopError> {
    let allowed: bool = transaction
        .query_one(
            "SELECT COUNT(*) = cardinality($1::INT[]) FROM users
         WHERE id = ANY($1) AND paid_item_allowed(paid_boosts_policy(universe_id), $2)",
            &[&players, &category.key()],
        )
        .await?
        .get(0);
    if !allowed {
        return Err(PremiumShopError::Conflict("paid_boosts_disabled"));
    }
    Ok(())
}

impl PremiumCategory {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Booster => "booster",
            Self::Officer => "officer",
            Self::ResourcePack => "resource_pack",
        }
    }

    fn parse(key: &str) -> Result<Self, PremiumShopError> {
        [Self::Booster, Self::Officer, Self::ResourcePack]
            .into_iter()
            .find(|category| category.key() == key)
            .ok_or_else(|| PremiumShopError::Database(format!("unknown category: {key}")))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PremiumItem {
    pub code: String,
    pub category: PremiumCategory,
    /// Effects of one group do not add up.
    pub group: Option<String>,
    pub price: i32,
    /// `None` for resource packs.
    pub duration_hours: Option<i32>,
    /// Percentages by effect, or amounts by resource. The keys are explained
    /// in step 167.
    pub effects: BTreeMap<String, f64>,
    pub active: bool,
}

pub(crate) const ITEM_COLUMNS: &str =
    "code, category, effect_group, price, duration_hours, effects, active";

impl PremiumItem {
    pub(crate) fn read(row: &Row) -> Result<Self, PremiumShopError> {
        Ok(Self {
            code: row.get("code"),
            category: PremiumCategory::parse(row.get("category"))?,
            group: row.get("effect_group"),
            price: row.get("price"),
            duration_hours: row.get("duration_hours"),
            effects: read_effects(row)?,
            active: row.get("active"),
        })
    }

    pub fn as_json(&self) -> Value {
        json!({
            "code": self.code,
            "category": self.category.key(),
            "group": self.group,
            "price": self.price,
            "durationHours": self.duration_hours,
            "effects": self.effects,
        })
    }

    /// What a gift stored.
    fn from_snapshot(snapshot: &Value) -> Option<Self> {
        Some(Self {
            code: snapshot["code"].as_str()?.to_owned(),
            category: PremiumCategory::parse(snapshot["category"].as_str()?).ok()?,
            group: snapshot["group"].as_str().map(str::to_owned),
            price: i32::try_from(snapshot["price"].as_i64()?).ok()?,
            duration_hours: snapshot["durationHours"]
                .as_i64()
                .and_then(|hours| i32::try_from(hours).ok()),
            effects: snapshot["effects"]
                .as_object()?
                .iter()
                .map(|(key, value)| Some((key.clone(), value.as_f64()?)))
                .collect::<Option<_>>()?,
            active: true,
        })
    }

    fn resources(&self) -> [i64; 3] {
        ["metal", "crystal", "deuterium"]
            .map(|key| self.effects.get(key).map_or(0, |amount| *amount as i64))
    }
}

fn read_effects(row: &Row) -> Result<BTreeMap<String, f64>, PremiumShopError> {
    row.try_get::<_, Json<BTreeMap<String, f64>>>("effects")
        .map(|effects| effects.0)
        .map_err(PremiumShopError::from)
}

#[derive(Debug, Clone, PartialEq)]
pub struct PremiumEffectRow {
    pub item_code: String,
    pub group: String,
    pub effects: BTreeMap<String, f64>,
    pub starts_at_unix: i64,
    pub ends_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PremiumShopView {
    pub flex_shop: FlexShop,
    /// Base travel factors for one-way shop estimates, before premium effects.
    pub travel: Option<(i32, i32)>,
    pub paid_boosts: String,
    pub requires_two_factor: bool,
    pub needs_two_factor: bool,
    pub balance: i32,
    /// With the prices of now.
    pub items: Vec<PremiumItem>,
    /// The sales behind those prices.
    pub sales: Vec<RunningSale>,
    /// Everything bought that has not ended, also what starts later.
    pub effects: Vec<PremiumEffectRow>,
    /// Resource packs delivered in the last 24 hours, and when each can be bought
    /// again.
    pub resource_packs: Vec<(String, i64)>,
}

#[derive(Debug, Clone)]
pub struct PremiumPurchaseInput {
    /// The same id again returns the first answer and takes nothing.
    pub command_id: String,
    pub item_code: String,
    /// The price that the player saw.
    pub price: i32,
    /// Where a resource pack is delivered.
    pub planet_id: Option<i32>,
    /// Name of the player a gift is for.
    pub gift_to: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PremiumGiftRow {
    pub id: i64,
    pub sender: String,
    pub recipient: String,
    /// Whether the player who asks sent it.
    pub is_own: bool,
    pub item: Value,
    pub state: String,
    pub created_at_unix: i64,
    pub expires_at_unix: i64,
}

impl Database {
    async fn premium_client(&self) -> Result<deadpool_postgres::Client, PremiumShopError> {
        self.pool
            .get()
            .await
            .map_err(|error| PremiumShopError::Database(error.to_string()))
    }

    pub async fn dark_matter_entries(
        &self,
        user_id: i32,
        before: Option<i64>,
        limit: i64,
    ) -> Result<Vec<DarkMatterEntry>, PremiumShopError> {
        let rows = self
            .premium_client()
            .await?
            .query(
                &format!(
                    "SELECT id, amount, balance_after, kind, reference,
                            EXTRACT(EPOCH FROM created_at)::BIGINT AS created
                     FROM dark_matter_ledger
                     WHERE user_id = $1 AND {}
                     ORDER BY created_at DESC, id DESC LIMIT $3",
                    crate::older_than("dark_matter_ledger", "", "created_at", "$2::BIGINT")
                ),
                &[&user_id, &before, &limit.clamp(1, 100)],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| {
                let kind: String = row.get("kind");
                let amount = row.get("amount");
                DarkMatterEntry {
                    id: row.get("id"),
                    amount,
                    balance_after: row.get("balance_after"),
                    origin: origin(&kind, amount),
                    kind,
                    reference: row.get("reference"),
                    created_at_unix: row.get("created"),
                }
            })
            .collect())
    }

    /// Everything on sale, with what the player has.
    pub async fn premium_shop(&self, user_id: i32) -> Result<PremiumShopView, PremiumShopError> {
        let client = self.premium_client().await?;
        let player = client
            .query_opt(
                "SELECT p.dark_matter, paid_boosts_policy(p.universe_id), p.universe_id,
                        u.speed, u.fleet_speed_multiplier_milli
                 FROM users p JOIN universes u ON u.id = p.universe_id WHERE p.id = $1",
                &[&user_id],
            )
            .await?
            .ok_or(PremiumShopError::NotFound("player"))?;
        let balance = player.get("dark_matter");
        let paid_boosts: String = player.get(1);
        let items = client
            .query(
                &format!(
                    "SELECT {ITEM_COLUMNS} FROM premium_items WHERE active AND paid_item_allowed($1, category) ORDER BY position, code"
                ),
                &[&paid_boosts],
            )
            .await?;
        let effects = client
            .query(
                "SELECT item_code, effect_group, effects,
                        EXTRACT(EPOCH FROM starts_at)::BIGINT AS starts,
                        EXTRACT(EPOCH FROM ends_at)::BIGINT AS ends
                 FROM premium_effects WHERE user_id = $1 AND ends_at > clock_timestamp()
                 ORDER BY ends_at, id",
                &[&user_id],
            )
            .await?;
        let packs = client
            .query(
                "SELECT purchase.item_code,
                        EXTRACT(EPOCH FROM MAX(purchase.created_at) + INTERVAL '24 hours')
                            ::BIGINT AS again
                 FROM (
                    SELECT item_code, created_at FROM premium_purchases
                    WHERE user_id = $1 AND item->>'category' = 'resource_pack'
                      AND created_at > clock_timestamp() - INTERVAL '24 hours'
                    UNION ALL
                    SELECT change->'ShopGrant'->>'code', decided_at FROM staff_grants
                    WHERE player_id = $1 AND action = 'player.shop_grant' AND status = 'approved'
                      AND decided_at > now() - INTERVAL '24 hours'
                      AND change #>> '{ShopGrant,snapshot,category}' = 'resource_pack'
                 ) AS purchase
                 GROUP BY purchase.item_code ORDER BY purchase.item_code",
                &[&user_id],
            )
            .await?;
        let mut sales = running_sales(&**client, &[SaleTarget::Item]).await?;
        let mut items = items
            .iter()
            .map(PremiumItem::read)
            .collect::<Result<Vec<_>, _>>()?;
        sales.retain(|sale| items.iter().any(|item| item.code == sale.code));
        for item in &mut items {
            if let Some(sale) = sales.iter().find(|sale| sale.code == item.code) {
                item.price = dark_matter_price(sale.price)?;
            }
        }
        let (requires_two_factor, needs_two_factor) = purchase_policy(&**client, user_id).await?;
        // An unavailable estimate must not block reading the shop.
        let travel = if items.iter().any(|item| item.code == "booster-fleet-speed") {
            let universe = crate::UniverseFlightSettings {
                speed: player.get("speed"),
                fleet_speed_multiplier_milli: player.get("fleet_speed_multiplier_milli"),
            };
            crate::config::load_balance_for(&**client, Some(player.get("universe_id")))
                .await
                .ok()
                .map(|settings| {
                    (
                        universe.speed,
                        universe.combined_fleet_speed_milli(settings.fleet.speed_multiplier_milli),
                    )
                })
        } else {
            None
        };
        Ok(PremiumShopView {
            flex_shop: flex_shop::policy(&**client, player.get("universe_id")).await?,
            travel,
            paid_boosts,
            requires_two_factor,
            needs_two_factor,
            balance,
            items,
            sales,
            effects: effects
                .iter()
                .map(|row| {
                    Ok(PremiumEffectRow {
                        item_code: row.get("item_code"),
                        group: row.get("effect_group"),
                        effects: read_effects(row)?,
                        starts_at_unix: row.get("starts"),
                        ends_at_unix: row.get("ends"),
                    })
                })
                .collect::<Result<_, PremiumShopError>>()?,
            resource_packs: packs
                .iter()
                .map(|row| (row.get("item_code"), row.get("again")))
                .collect(),
        })
    }

    /// Buys an item for Dark Matter, for the player or as a gift. Everything
    /// happens in one transaction: a purchase that is refused costs nothing
    /// (PRM-006).
    pub async fn buy_premium_item(
        &self,
        user_id: i32,
        input: &PremiumPurchaseInput,
    ) -> Result<Value, PremiumShopError> {
        self.buy_premium_item_with_code(user_id, input, None).await
    }

    pub(crate) async fn purchase_premium_item(
        &self,
        user_id: i32,
        input: &PremiumPurchaseInput,
        code: Option<&str>,
    ) -> Result<Value, PremiumShopError> {
        if !(8..=64).contains(&input.command_id.len()) || !input.command_id.is_ascii() {
            return Err(PremiumShopError::Invalid("command_id"));
        }
        let mut client = self.premium_client().await?;
        let transaction = client.transaction().await?;
        // Planets are locked before players everywhere, and the universe before
        // both, as for a launch. Then no merge begins in the middle of this.
        let mut refused = None;
        let planet = match input.planet_id {
            Some(planet_id) => {
                refused = closed_to_deliveries(&transaction, user_id).await?;
                lock_planet(&transaction, user_id, planet_id, None).await?;
                Some(planet_id)
            }
            None => None,
        };
        // Purchases of one player follow one another, and a gift locks both
        // players in the order of their ids.
        let recipient = match &input.gift_to {
            Some(name) => Some(find_recipient(&transaction, user_id, name).await?),
            None => None,
        };
        let mut players = vec![user_id];
        players.extend(recipient);
        transaction
            .query(
                "SELECT id FROM users WHERE id = ANY($1) ORDER BY id FOR NO KEY UPDATE",
                &[&players],
            )
            .await?;
        if let Some(before) = transaction
            .query_opt(
                "SELECT item_code, planet_id, recipient_id, answer FROM premium_purchases
                 WHERE user_id = $1 AND command_id = $2",
                &[&user_id, &input.command_id],
            )
            .await?
        {
            let same = before.get::<_, Value>("answer").get("quoteId").is_none()
                && before.get::<_, String>("item_code") == input.item_code
                && before.get::<_, Option<i32>>("planet_id") == planet
                && before.get::<_, Option<i32>>("recipient_id") == recipient;
            return if same {
                Ok(before.get("answer"))
            } else {
                Err(PremiumShopError::Conflict("command_id_reused"))
            };
        }
        // Not before the answer to a purchase that was already made.
        if let Some(refused) = refused {
            return Err(refused);
        }
        if !email_is_verified(&*transaction, user_id).await? {
            return Err(PremiumShopError::EmailUnverified);
        }
        let item = locked_shop_item(&transaction, &input.item_code).await?;
        ensure_allowed(&transaction, &players, item.category).await?;
        let priced = Priced {
            target: SaleTarget::Item,
            code: &item.code,
            currency: None,
            regular: item.price.into(),
        };
        let quote = quote(&transaction, user_id, priced, code).await?;
        if quote.price != i64::from(input.price) {
            return Err(PremiumShopError::Conflict("price_changed"));
        }
        let is_pack = item.category == PremiumCategory::ResourcePack;
        if is_pack && recipient.is_some() {
            return Err(PremiumShopError::Conflict("not_as_a_gift"));
        }
        if is_pack != planet.is_some() {
            return Err(PremiumShopError::Invalid("planet_id"));
        }

        let purchase_id: i64 = transaction
            .query_one(
                "INSERT INTO premium_purchases
                    (user_id, command_id, item_code, planet_id, recipient_id, item, price,
                     regular_price)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
                &[
                    &user_id,
                    &input.command_id,
                    &item.code,
                    &planet,
                    &recipient,
                    &item.as_json(),
                    &input.price,
                    &item.price,
                ],
            )
            .await?
            .get("id");
        let reference = purchase_id.to_string();
        let kind = if recipient.is_some() {
            "gift_sent"
        } else {
            "shop"
        };
        let balance = pay(&transaction, user_id, input.price, kind, &reference).await?;
        record_use(
            &transaction,
            user_id,
            &quote,
            UsedFor::Purchase(purchase_id),
        )
        .await?;
        add_purchase_points(&transaction, user_id, purchase_id, input.price).await?;
        let mut answer = json!({
            "purchaseId": purchase_id,
            "item": item.as_json(),
            "paid": input.price,
            "balance": balance,
        });
        if let Some(recipient) = recipient {
            answer["giftId"] = send_gift(&transaction, user_id, recipient, purchase_id, &item)
                .await?
                .into();
        } else if let Some(planet) = planet {
            deliver_pack(&transaction, user_id, planet, Some(purchase_id), &item).await?;
            answer["planetId"] = planet.into();
        } else {
            answer["endsAt"] = start_effect(&transaction, user_id, Some(purchase_id), &item)
                .await?
                .into();
        }
        transaction
            .execute(
                "UPDATE premium_purchases SET answer = $2 WHERE id = $1",
                &[&purchase_id, &answer],
            )
            .await?;
        transaction.commit().await?;
        Ok(answer)
    }

    /// Gifts sent and received, newest first.
    pub async fn premium_gifts(
        &self,
        user_id: i32,
    ) -> Result<Vec<PremiumGiftRow>, PremiumShopError> {
        let rows = self
            .premium_client()
            .await?
            .query(
                "SELECT gift.id, sender.username AS sender, recipient.username AS recipient,
                        gift.sender_id = $1 AS own, purchase.item, gift.state,
                        EXTRACT(EPOCH FROM gift.created_at)::BIGINT AS created,
                        EXTRACT(EPOCH FROM gift.expires_at)::BIGINT AS expires
                 FROM premium_gifts AS gift
                 JOIN premium_purchases AS purchase ON purchase.id = gift.purchase_id
                 JOIN users AS sender ON sender.id = gift.sender_id
                 JOIN users AS recipient ON recipient.id = gift.recipient_id
                 WHERE gift.sender_id = $1 OR gift.recipient_id = $1
                 ORDER BY gift.created_at DESC, gift.id DESC LIMIT 100",
                &[&user_id],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| PremiumGiftRow {
                id: row.get("id"),
                sender: row.get("sender"),
                recipient: row.get("recipient"),
                is_own: row.get("own"),
                item: row.get("item"),
                state: row.get("state"),
                created_at_unix: row.get("created"),
                expires_at_unix: row.get("expires"),
            })
            .collect())
    }

    /// The receiver takes a gift, which starts its effect, or refuses it, which
    /// returns the price to the sender.
    pub async fn answer_premium_gift(
        &self,
        user_id: i32,
        gift_id: i64,
        accept: bool,
    ) -> Result<Value, PremiumShopError> {
        let mut client = self.premium_client().await?;
        let transaction = client.transaction().await?;
        let gift = transaction
            .query_opt(
                "SELECT gift.sender_id, gift.purchase_id, gift.state, purchase.item,
                        gift.expires_at <= clock_timestamp() AS over
                 FROM premium_gifts AS gift
                 JOIN premium_purchases AS purchase ON purchase.id = gift.purchase_id
                 WHERE gift.id = $1 AND gift.recipient_id = $2 FOR UPDATE OF gift",
                &[&gift_id, &user_id],
            )
            .await?
            .ok_or(PremiumShopError::NotFound("gift"))?;
        let wanted = if accept { "accepted" } else { "declined" };
        let state: String = gift.get("state");
        if state == wanted {
            return Ok(json!({ "state": wanted }));
        }
        if state != "sent" || gift.get("over") {
            return Err(PremiumShopError::Conflict("gift_closed"));
        }
        let mut answer = json!({ "state": wanted });
        if accept {
            let item = PremiumItem::from_snapshot(&gift.get("item"))
                .ok_or_else(|| PremiumShopError::Database("unreadable gift".to_string()))?;
            transaction
                .query(
                    "SELECT id FROM users WHERE id = $1 FOR NO KEY UPDATE",
                    &[&user_id],
                )
                .await?;
            ensure_allowed(&transaction, &[user_id], item.category).await?;
            let purchase = gift.get::<_, i64>("purchase_id");
            answer["endsAt"] = start_effect(&transaction, user_id, Some(purchase), &item)
                .await?
                .into();
        }
        close_gift(&transaction, gift_id, wanted).await?;
        transaction.commit().await?;
        Ok(answer)
    }

    /// Returns the price of gifts that nobody accepted in time. For the
    /// scheduler; returns how many.
    pub async fn return_expired_gifts(&self, limit: i64) -> Result<usize, PremiumShopError> {
        let mut client = self.premium_client().await?;
        let transaction = client.transaction().await?;
        let due = transaction
            .query(
                "SELECT id FROM premium_gifts
                 WHERE state = 'sent' AND expires_at <= clock_timestamp()
                 ORDER BY sender_id, id LIMIT $1 FOR UPDATE SKIP LOCKED",
                &[&limit],
            )
            .await?;
        for gift in &due {
            close_gift(&transaction, gift.get("id"), "expired").await?;
        }
        transaction.commit().await?;
        Ok(due.len())
    }
}

/// Resource packs, one of each in 24 hours (PRM-008).
async fn closed_to_deliveries(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<Option<PremiumShopError>, PremiumShopError> {
    let universe_id: Option<i64> = transaction
        .query_opt("SELECT universe_id FROM users WHERE id = $1", &[&user_id])
        .await?
        .and_then(|row| row.get("universe_id"));
    let Some(universe_id) = universe_id else {
        return Err(PremiumShopError::NotFound("planet"));
    };
    match universe_flight_settings(transaction, universe_id).await {
        Ok(_) => Ok(None),
        Err(UniverseFlightError::Merging(merge)) => {
            Ok(Some(PremiumShopError::UniverseMerging(merge)))
        }
        Err(UniverseFlightError::NotOnline(access)) => {
            Ok(Some(PremiumShopError::UniverseNotOnline(Box::new(access))))
        }
        Err(UniverseFlightError::NotFound) => Err(PremiumShopError::NotFound("planet")),
        Err(UniverseFlightError::Database(error)) => Err(PremiumShopError::Database(error)),
    }
}

async fn locked_shop_item(
    transaction: &Transaction<'_>,
    code: &str,
) -> Result<PremiumItem, PremiumShopError> {
    transaction
        .query_opt(
            &format!(
                "SELECT {ITEM_COLUMNS} FROM premium_items WHERE code = $1 AND active FOR SHARE"
            ),
            &[&code],
        )
        .await?
        .ok_or(PremiumShopError::NotFound("item"))
        .and_then(|row| PremiumItem::read(&row))
}

/// Deliver in the approving staff transaction. No purchase, payment, transferable
/// prize or refund entitlement is created. The caller owns approval and replay checks.
pub(crate) async fn staff_shop_grant(
    tx: &crate::cached::Transaction<'_>,
    user_id: i32,
    code: &str,
    cosmetic: bool,
    planet_id: Option<i32>,
    expected_price: i32,
) -> Result<Value, PremiumShopError> {
    if expected_price <= 0 {
        return Err(PremiumShopError::Invalid("price"));
    }
    if planet_id.is_some_and(|id| cosmetic || id <= 0) {
        return Err(PremiumShopError::Invalid("planet_id"));
    }
    // Same lock order as a purchase, including settlement under the previous
    // production modifiers before a resource pack is credited.
    if let Some(error) = closed_to_deliveries(tx, user_id).await? {
        return Err(error);
    }
    if let Some(planet) = planet_id {
        lock_planet(tx, user_id, planet, None).await?;
    }
    let player = tx
        .query_opt(
            "SELECT email_verified, is_bot FROM users
         WHERE id = $1 AND NOT is_banned AND account_status = 'active'
           AND (NOT is_bot OR ($2 AND bot_society_enabled(id,'avatar')))
           AND NOT privacy_erasure_pending AND NOT privacy_restriction_active
           AND privacy_erased_at IS NULL AND COALESCE(registration_review, 'approved') = 'approved'
           AND NOT EXISTS (SELECT 1 FROM privacy_held_accounts WHERE user_id = users.id)
         FOR NO KEY UPDATE OF users",
            &[&user_id, &cosmetic],
        )
        .await?
        .ok_or(PremiumShopError::NotFound("player"))?;
    if !player.get::<_, bool>("email_verified") {
        return Err(PremiumShopError::EmailUnverified);
    }
    let mut result = json!({"code": code, "cosmetic": cosmetic, "price": expected_price});
    if cosmetic {
        let (offer, price) = crate::cosmetics::shop_cosmetic(tx, user_id, code).await?;
        // Never consume a limited edition on a computer-controlled account.
        if player.get::<_, bool>("is_bot")
            && (offer.kind != "avatar" || offer.stock_limit.is_some())
        {
            return Err(PremiumShopError::NotFound("player"));
        }
        if price != expected_price {
            return Err(PremiumShopError::Conflict("price_changed"));
        }
        crate::promotions::refuse_own_price(tx, user_id, "cosmetic", code).await?;
        if !crate::cosmetics::give_cosmetic(
            tx,
            user_id,
            code,
            "promotion",
            &format!("staff:{code}"),
        )
        .await?
        {
            return Err(PremiumShopError::Conflict("already_owned"));
        }
        result["item"] = offer.snapshot();
    } else {
        let item = locked_shop_item(tx, code).await?;
        ensure_allowed(tx, &[user_id], item.category).await?;
        if item.price != expected_price {
            return Err(PremiumShopError::Conflict("price_changed"));
        }
        if (item.category == PremiumCategory::ResourcePack) != planet_id.is_some() {
            return Err(PremiumShopError::Invalid("planet_id"));
        }
        crate::promotions::refuse_own_price(tx, user_id, "item", code).await?;
        result["item"] = item.as_json();
        if let Some(planet) = planet_id {
            deliver_pack(tx, user_id, planet, None, &item).await?;
            result["planetId"] = planet.into();
        } else {
            result["endsAt"] = apply_effect(tx, user_id, None, &item).await?.into();
        }
    }
    Ok(result)
}

async fn deliver_pack(
    transaction: &crate::cached::Transaction<'_>,
    user_id: i32,
    planet_id: i32,
    purchase_id: Option<i64>,
    item: &PremiumItem,
) -> Result<(), PremiumShopError> {
    check_pack_limit(transaction, user_id, purchase_id, item).await?;
    add_resources(transaction, Site::Planet(planet_id), item.resources()).await?;
    Ok(())
}

async fn check_pack_limit(
    transaction: &crate::cached::Transaction<'_>,
    user_id: i32,
    purchase_id: Option<i64>,
    item: &PremiumItem,
) -> Result<(), PremiumShopError> {
    let bought = transaction
        .query_opt(
            "SELECT 1 FROM premium_purchases
             WHERE user_id = $1 AND item_code = $2 AND id IS DISTINCT FROM $3::BIGINT
               AND created_at > clock_timestamp() - INTERVAL '24 hours'
             UNION ALL
             SELECT 1 FROM staff_grants
             WHERE player_id = $1 AND action = 'player.shop_grant' AND status = 'approved'
               AND decided_at > now() - INTERVAL '24 hours'
               AND change->'ShopGrant'->>'code' = $2
               AND change->'ShopGrant'->>'cosmetic' = 'false'
             LIMIT 1",
            &[&user_id, &item.code, &purchase_id],
        )
        .await?;
    if bought.is_some() {
        return Err(PremiumShopError::Conflict("once_per_day"));
    }
    Ok(())
}

/// Puts a booster or officer to work and returns its end in Unix seconds. The
/// caller has locked the player.
pub(crate) async fn start_effect(
    transaction: &Transaction<'_>,
    user_id: i32,
    purchase_id: Option<i64>,
    item: &PremiumItem,
) -> Result<i64, PremiumShopError> {
    require_purchase_factor(transaction, user_id).await?;
    apply_effect(transaction, user_id, purchase_id, item).await
}

// Player purchases enter via start_effect. Staff delivery is separately
// authorized and must never borrow a player's session or purchase proof.
async fn apply_effect(
    transaction: &Transaction<'_>,
    user_id: i32,
    purchase_id: Option<i64>,
    item: &PremiumItem,
) -> Result<i64, PremiumShopError> {
    let (Some(group), Some(hours)) = (&item.group, item.duration_hours) else {
        return Err(PremiumShopError::Database(format!(
            "{} has no duration",
            item.code
        )));
    };
    let now: i64 = transaction
        .query_one(&format!("SELECT {NOW_MICROS} AS now"), &[])
        .await?
        .get("now");
    let mut bought = load_effects(transaction, user_id, group, now).await?;
    let before = combined(&bought, now);
    // The same item again goes on where the first one ends (PRM-005).
    let start = bought
        .iter()
        .filter(|effect| effect.item_code == item.code)
        .map(|effect| effect.end)
        .fold(now, i64::max);
    let end = start + i64::from(hours) * HOUR_MICROS;
    if end - now > LONGEST_EFFECT_DAYS * 24 * HOUR_MICROS {
        return Err(PremiumShopError::Conflict("too_long"));
    }
    bought.push(BoughtEffect {
        item_code: item.code.clone(),
        effects: item.effects.clone(),
        start,
        end,
    });
    let after = combined(&bought, now);
    if before == after {
        // A stronger one runs for the whole time.
        return Err(PremiumShopError::Conflict("no_effect"));
    }
    transaction
        .execute(
            "INSERT INTO premium_effects
                (user_id, purchase_id, item_code, effect_group, effects, starts_at, ends_at)
             VALUES ($1, $2, $3, $4, $5,
                     TIMESTAMPTZ 'epoch' + $6::BIGINT * INTERVAL '1 microsecond',
                     TIMESTAMPTZ 'epoch' + $7::BIGINT * INTERVAL '1 microsecond')",
            &[
                &user_id,
                &purchase_id,
                &item.code,
                group,
                &Json(&item.effects),
                &start,
                &end,
            ],
        )
        .await?;
    write_modifiers(transaction, user_id, group, &after, now).await?;
    Ok(end / 1_000_000)
}

struct BoughtEffect {
    item_code: String,
    effects: BTreeMap<String, f64>,
    start: i64,
    end: i64,
}

async fn load_effects(
    transaction: &Transaction<'_>,
    user_id: i32,
    group: &str,
    now: i64,
) -> Result<Vec<BoughtEffect>, PremiumShopError> {
    transaction
        .query(
            "SELECT item_code, effects,
                    (EXTRACT(EPOCH FROM starts_at) * 1000000)::BIGINT AS start,
                    (EXTRACT(EPOCH FROM ends_at) * 1000000)::BIGINT AS finish
             FROM premium_effects
             WHERE user_id = $1 AND effect_group = $2
               AND ends_at > TIMESTAMPTZ 'epoch' + $3::BIGINT * INTERVAL '1 microsecond'",
            &[&user_id, &group, &now],
        )
        .await?
        .iter()
        .map(|row| {
            Ok(BoughtEffect {
                item_code: row.get("item_code"),
                effects: read_effects(row)?,
                start: row.get("start"),
                end: row.get("finish"),
            })
        })
        .collect()
}

/// For each effect, what the strongest purchase gives at each time from now.
fn combined(bought: &[BoughtEffect], now: i64) -> BTreeMap<String, Vec<Boost>> {
    let mut by_effect: BTreeMap<String, Vec<Boost>> = BTreeMap::new();
    for effect in bought {
        for (key, percent) in &effect.effects {
            by_effect.entry(key.clone()).or_default().push(Boost {
                start: effect.start,
                end: effect.end,
                percent: *percent,
            });
        }
    }
    by_effect
        .into_iter()
        .map(|(key, boosts)| (key, strongest(&boosts, now)))
        .collect()
}

/// Replaces what a group gives to production and working time from now on. What
/// it gave until now stays, for planets that were not read since.
async fn write_modifiers(
    transaction: &Transaction<'_>,
    user_id: i32,
    group: &str,
    spans: &BTreeMap<String, Vec<Boost>>,
    now: i64,
) -> Result<(), PremiumShopError> {
    let source = format!("premium:{group}");
    transaction
        .execute(
            "DELETE FROM gameplay_modifiers
             WHERE user_id = $1 AND source = $2
               AND starts_at >= TIMESTAMPTZ 'epoch' + $3::BIGINT * INTERVAL '1 microsecond'",
            &[&user_id, &source, &now],
        )
        .await?;
    transaction
        .execute(
            "UPDATE gameplay_modifiers
             SET ends_at = TIMESTAMPTZ 'epoch' + $3::BIGINT * INTERVAL '1 microsecond'
             WHERE user_id = $1 AND source = $2
               AND ends_at > TIMESTAMPTZ 'epoch' + $3::BIGINT * INTERVAL '1 microsecond'",
            &[&user_id, &source, &now],
        )
        .await?;
    for effect in ModifierEffect::ALL {
        for span in spans.get(effect.key()).into_iter().flatten() {
            transaction
                .execute(
                    "INSERT INTO gameplay_modifiers
                        (user_id, effect, bonus_percent, source, starts_at, ends_at)
                     VALUES ($1, $2, $3, $4,
                             TIMESTAMPTZ 'epoch' + $5::BIGINT * INTERVAL '1 microsecond',
                             TIMESTAMPTZ 'epoch' + $6::BIGINT * INTERVAL '1 microsecond')",
                    &[
                        &user_id,
                        &effect.key(),
                        &span.percent,
                        &source,
                        &span.start,
                        &span.end,
                    ],
                )
                .await?;
        }
    }
    Ok(())
}

/// Effects that act neither on production nor on working time. They are read
/// where they apply.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PremiumBonuses {
    /// More waiting building orders on each planet.
    pub building_queue: i32,
    /// More fleets in flight.
    pub fleet_slots: i32,
    pub fleet_speed_percent: f64,
    /// Fewer ships lost in combat.
    pub ship_losses_percent: f64,
    /// Stronger defences.
    pub defence_percent: f64,
    /// 50 divides what an attacker can load by 1.5.
    pub protection_percent: f64,
}

/// What a player has bought and can use at this moment.
pub async fn premium_bonuses(
    client: &(impl GenericClient + Sync),
    user_id: i32,
) -> Result<PremiumBonuses, tokio_postgres::Error> {
    let rows = client
        .query(
            // Within a group the strongest counts, groups add up.
            "SELECT key, SUM(percent)::DOUBLE PRECISION AS total FROM (
                 SELECT effect.key, MAX(effect.value::DOUBLE PRECISION) AS percent
                 FROM premium_effects AS bought
                 CROSS JOIN LATERAL jsonb_each_text(bought.effects) AS effect
                 WHERE bought.user_id = $1 AND bought.starts_at <= clock_timestamp()
                   AND bought.ends_at > clock_timestamp()
                 GROUP BY bought.effect_group, effect.key
             ) AS strongest GROUP BY key
             UNION ALL
             SELECT 'general', 1::DOUBLE PRECISION WHERE active_player_class($1)='general'",
            &[&user_id],
        )
        .await?;
    let mut bonuses = PremiumBonuses::default();
    let mut general = false;
    for row in &rows {
        let total: f64 = row.get("total");
        match row.get("key") {
            "building_queue" => bonuses.building_queue = total as i32,
            "general" => general = true,
            "fleet_slots" => bonuses.fleet_slots = total as i32,
            "fleet_speed" => bonuses.fleet_speed_percent = total,
            "ship_losses" => bonuses.ship_losses_percent = total,
            "defence" => bonuses.defence_percent = total,
            "protection" => bonuses.protection_percent = total,
            // Those in gameplay_modifiers.
            _ => {}
        }
    }
    if general {
        bonuses.fleet_slots += 2;
        bonuses.fleet_speed_percent += 20.0;
    }
    Ok(bonuses)
}

// ---------------------------------------------------------------------------
// Gifts
// ---------------------------------------------------------------------------

/// A player of the same universe who can sign in. The same answer for an
/// unknown player and for one who blocked the sender (MSG-005).
pub(crate) async fn find_recipient(
    transaction: &Transaction<'_>,
    sender: i32,
    name: &str,
) -> Result<i32, PremiumShopError> {
    let recipient: i32 = transaction
        .query_opt(
            "SELECT recipient.id FROM users AS recipient
             JOIN users AS sender ON sender.id = $1 AND sender.universe_id = recipient.universe_id
             WHERE LOWER(recipient.username) = LOWER($2) AND NOT recipient.is_banned
               AND recipient.email_verified",
            &[&sender, &name.trim()],
        )
        .await?
        .ok_or(PremiumShopError::NotFound("recipient"))?
        .get("id");
    if recipient == sender {
        return Err(PremiumShopError::Invalid("gift_to"));
    }
    for (owner, other) in [(sender, recipient), (recipient, sender)] {
        if player_has_blocked(transaction, owner, other, BlockArea::Invitations).await? {
            return Err(PremiumShopError::NotFound("recipient"));
        }
    }
    Ok(recipient)
}

async fn send_gift(
    transaction: &Transaction<'_>,
    sender: i32,
    recipient: i32,
    purchase_id: i64,
    item: &PremiumItem,
) -> Result<i64, PremiumShopError> {
    let open: i64 = transaction
        .query_one(
            "SELECT COUNT(*) AS open FROM premium_gifts WHERE sender_id = $1 AND state = 'sent'",
            &[&sender],
        )
        .await?
        .get("open");
    if open >= OPEN_GIFTS {
        return Err(PremiumShopError::Conflict("too_many_gifts"));
    }
    let gift: i64 = transaction
        .query_one(
            "INSERT INTO premium_gifts (purchase_id, sender_id, recipient_id, expires_at)
             VALUES ($1, $2, $3, clock_timestamp() + $4 * INTERVAL '1 day') RETURNING id",
            &[&purchase_id, &sender, &recipient, &f64::from(GIFT_DAYS)],
        )
        .await?
        .get("id");
    tell(
        transaction,
        recipient,
        json!({"giftId": gift, "item": item.code, "event": "gift_received"}),
    )
    .await?;
    Ok(gift)
}

/// Ends a waiting gift, whose row the caller has locked.
async fn close_gift(
    transaction: &Transaction<'_>,
    gift_id: i64,
    state: &str,
) -> Result<(), PremiumShopError> {
    let gift = transaction
        .query_one(
            "UPDATE premium_gifts AS gift SET state = $2, decided_at = clock_timestamp()
             FROM premium_purchases AS purchase
             WHERE gift.id = $1 AND gift.state = 'sent' AND purchase.id = gift.purchase_id
             RETURNING gift.sender_id, purchase.id AS purchase, purchase.price,
                       purchase.item_code",
            &[&gift_id, &state],
        )
        .await?;
    let sender = gift.get("sender_id");
    if state != "accepted" {
        // What was really paid, which a code or a sale may have lowered.
        let paid: i32 = gift.get("price");
        let purchase: i64 = gift.get("purchase");
        if paid > 0 {
            let entry = NewEntry {
                user_id: sender,
                amount: paid,
                kind: "gift_returned",
                reference: Some(&purchase.to_string()),
                note: None,
                staff_id: None,
            };
            post_entry(transaction, &entry).await?;
        }
        undo_purchase(transaction, sender, purchase).await?;
    }
    tell(
        transaction,
        sender,
        json!({
            "giftId": gift_id,
            "item": gift.get::<_, String>("item_code"),
            "event": format!("gift_{state}"),
        }),
    )
    .await
}

pub(crate) async fn tell(
    transaction: &Transaction<'_>,
    user_id: i32,
    metadata: Value,
) -> Result<(), PremiumShopError> {
    let input = NotificationInput {
        metadata: Some(metadata),
        ..NotificationInput::of(user_id, "purchase_notice")
    };
    notify(transaction, &input).await?;
    Ok(())
}
