//! The marketplace, settled by delivery (MKT-001 to MKT-013).
//!
//! A listing takes the goods, the fee, the ships and the fuel from the planet of
//! the seller and holds them in its row. Acceptance takes the same from the buyer
//! and launches both fleets in one transaction. Each fleet unloads when it
//! arrives; the trade ends when both have. How a listing can end:
//!
//! - cancelled by the seller, expired, or cancelled by the server because the
//!   seller was banned or erased or can no longer deliver: all of it goes back;
//! - accepted: the fee leaves the game, unused fuel goes back, and the fleets fly
//!   whatever happens to the players meanwhile. A receiver who lost the planet
//!   gets the goods on their first planet. If they have none, the goods go home.
//!
//! Lock order: the listing, accounts by id, planets by id.

mod intelligence;
mod repricing;
mod specializations;

pub use intelligence::MarketPairStats;

use game_fleet::movement::flight_distance;
use game_fleet::{Coordinates, FleetMissionType, Resources};
use game_marketplace::{fee, Resource, Terms};
use sha2::{Digest, Sha256};
use std::fmt;
use tokio_postgres::error::SqlState;
use tokio_postgres::GenericClient;

use crate::cached::{Cached, Transaction};
use crate::fleet::arrival::{add_resources, add_ships};
use crate::fleet::config::{load_fleet_server_config, FleetServerConfig};
use crate::fleet::launch::{
    deduct_launch_inventory, ensure_fleet_slots, ensure_source_inventory, ensure_source_resources,
    launch_time, lock_launch_account, lock_players, lock_source_location, AccountState,
};
use crate::fleet::notices::notify_fleet_owner;
use crate::fleet::trade::{delivery_site, launch_delivery, plan_delivery, NewDelivery};
use crate::fleet::types::{db_error_text, ArrivalDisposition, ClaimedMission, FleetWriteError};
use crate::fleet::types::{UNIVERSE_MERGING, UNIVERSE_NOT_ONLINE};
use crate::gameplay::lock_planet;
use crate::{
    email_is_verified, notify, player_has_blocked, BlockArea, CargoShips, Database, DbResult,
    GameplayWriteError, MergeAnnouncement, NotificationInput, UniversePlayAccess,
};

const COMMAND_ID_MAX_BYTES: usize = 64;
pub const MARKET_PAGE_MAX: i64 = 100;
/// Listings one run of the clean-up looks at.
const SWEEP_LIMIT: usize = 1_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarketError {
    NotFound(&'static str),
    Forbidden(&'static str),
    /// Only accounts with a verified address trade (IDN-005).
    EmailUnverified,
    AccountTooNew(i64),
    /// A merge of the universe is announced: no new trades.
    UniverseMerging(Box<MergeAnnouncement>),
    /// The universe left play after the request was let in.
    UniverseNotOnline(Box<UniversePlayAccess>),
    Invalid(String),
    /// The present state does not allow it.
    Conflict(&'static str),
    /// Someone else was faster, or the listing has ended.
    Gone,
    InsufficientShips,
    InsufficientResources,
    FleetSlotsExhausted,
    RateLimited {
        retry_after_seconds: i64,
    },
    /// Rolled back because of a concurrent change. The same call may succeed.
    Retryable(String),
    Database(String),
}

impl fmt::Display for MarketError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(what) => write!(formatter, "{what} not found"),
            Self::Forbidden(message) | Self::Conflict(message) => formatter.write_str(message),
            Self::Invalid(message) => formatter.write_str(message),
            Self::UniverseMerging(_) => formatter.write_str(UNIVERSE_MERGING),
            Self::UniverseNotOnline(_) => formatter.write_str(UNIVERSE_NOT_ONLINE),
            Self::AccountTooNew(seconds) => {
                write!(formatter, "Trading unlocks in {seconds} seconds")
            }
            Self::EmailUnverified => {
                formatter.write_str("Verify your email address before you trade")
            }
            Self::Gone => formatter.write_str("This listing is no longer open"),
            Self::InsufficientShips => formatter.write_str("Not enough cargo ships on this planet"),
            Self::InsufficientResources => {
                formatter.write_str("Not enough resources or fuel on this planet")
            }
            Self::FleetSlotsExhausted => formatter.write_str("No fleet slot is free"),
            Self::RateLimited {
                retry_after_seconds,
            } => write!(
                formatter,
                "Too many listings; try again in {retry_after_seconds} seconds"
            ),
            Self::Retryable(error) => write!(formatter, "concurrent change: {error}"),
            Self::Database(error) => write!(formatter, "marketplace database error: {error}"),
        }
    }
}

impl std::error::Error for MarketError {}

impl From<tokio_postgres::Error> for MarketError {
    fn from(error: tokio_postgres::Error) -> Self {
        let retryable = matches!(
            error.code(),
            Some(
                &SqlState::T_R_DEADLOCK_DETECTED
                    | &SqlState::T_R_SERIALIZATION_FAILURE
                    | &SqlState::LOCK_NOT_AVAILABLE
            )
        );
        let text = db_error_text(error);
        if retryable {
            Self::Retryable(text)
        } else {
            Self::Database(text)
        }
    }
}

impl From<deadpool_postgres::PoolError> for MarketError {
    fn from(error: deadpool_postgres::PoolError) -> Self {
        Self::Database(error.to_string())
    }
}

impl From<FleetWriteError> for MarketError {
    fn from(error: FleetWriteError) -> Self {
        match error {
            FleetWriteError::NotFound => Self::NotFound("Planet"),
            FleetWriteError::Restricted => Self::Forbidden("Your account cannot trade"),
            FleetWriteError::VacationMode => {
                Self::Conflict("Trade is not possible during your vacation")
            }
            FleetWriteError::UniverseMerging(merge) => Self::UniverseMerging(merge),
            FleetWriteError::UniverseNotOnline(access) => Self::UniverseNotOnline(access),
            FleetWriteError::Invalid(message) => Self::Invalid(message),
            FleetWriteError::FleetSlotsExhausted => Self::FleetSlotsExhausted,
            FleetWriteError::InsufficientShips => Self::InsufficientShips,
            FleetWriteError::InsufficientResources => Self::InsufficientResources,
            FleetWriteError::Retryable(error) => Self::Retryable(error),
            other => Self::Database(other.to_string()),
        }
    }
}

impl From<GameplayWriteError> for MarketError {
    fn from(error: GameplayWriteError) -> Self {
        match error {
            GameplayWriteError::NotFound => Self::NotFound("Planet"),
            GameplayWriteError::Retryable(error) => Self::Retryable(error),
            other => Self::Database(format!("{other:?}")),
        }
    }
}

type MarketResult<T> = Result<T, MarketError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketListingInput {
    /// Chosen by the caller, so that a repeated request lists nothing twice.
    pub command_id: String,
    pub planet_id: i32,
    pub offered_resource: String,
    pub offered_amount: i64,
    pub wanted_resource: String,
    pub wanted_amount: i64,
    pub ships: CargoShips,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketAcceptInput {
    pub command_id: String,
    pub listing_id: i64,
    pub planet_id: i32,
    pub ships: CargoShips,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MarketSort {
    #[default]
    Created,
    Seller,
    Place,
    Offered,
    Wanted,
    Price,
    Expires,
    Own,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MarketDirection {
    Asc,
    #[default]
    Desc,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MarketFilter {
    pub offered_resource: Option<String>,
    pub wanted_resource: Option<String>,
    pub min_amount: Option<i64>,
    pub max_amount: Option<i64>,
    pub min_wanted: Option<i64>,
    pub max_wanted: Option<i64>,
    pub min_price: Option<i64>,
    pub max_price: Option<i64>,
    pub galaxy: Option<i32>,
    pub system: Option<i32>,
    pub seller: Option<String>,
    pub hide_own: bool,
    /// Hours from now.
    pub expires_within: Option<i32>,
    pub sort: MarketSort,
    pub direction: MarketDirection,
    /// From 1.
    pub page: i64,
    pub page_size: i64,
}

/// One of the two fleets of a trade.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketDeliveryRow {
    pub fleet_id: i32,
    pub arrives_at_unix: i64,
    pub returns_at_unix: i64,
    pub fuel_consumed: i64,
    /// `None` on the way. `Some(false)`: the cargo went back to its owner.
    pub delivered: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketListingRow {
    pub id: i64,
    pub seller_id: i32,
    /// `None` once the account is erased.
    pub seller_name: Option<String>,
    pub planet_id: Option<i32>,
    /// Galaxy, system and position.
    pub planet_place: Option<(i32, i32, i32)>,
    pub offered_resource: String,
    pub offered_amount: i64,
    pub wanted_resource: String,
    pub wanted_amount: i64,
    pub price_milli: i64,
    pub fee_amount: i64,
    pub fuel_reserved: i64,
    pub ships: CargoShips,
    /// `open`, `under_way`, `completed`, `returned`, `cancelled` or `expired`.
    pub status: String,
    pub end_reason: Option<String>,
    pub created_at_unix: i64,
    pub repriced_at_unix: Option<i64>,
    pub expires_at_unix: i64,
    pub ended_at_unix: Option<i64>,
    pub buyer_id: Option<i32>,
    pub buyer_name: Option<String>,
    pub buyer_planet_id: Option<i32>,
    pub accepted_at_unix: Option<i64>,
    pub goods: Option<MarketDeliveryRow>,
    pub payment: Option<MarketDeliveryRow>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MarketSweep {
    pub expired: usize,
    pub cancelled: usize,
    /// What went wrong, one line per listing, for the operator's log only.
    pub errors: Vec<String>,
}

/// Values in force now. Fee and duration are fixed in a listing when it is made.
struct MarketSettings {
    fee_percent_milli: i64,
    duration_hours: i64,
    ratio_factor_milli: i64,
    max_open: i64,
    per_hour: i64,
}

impl MarketSettings {
    async fn load(transaction: &Transaction<'_>, universe_id: i64) -> MarketResult<Self> {
        Ok(Self {
            fee_percent_milli: setting_milli(transaction, universe_id, "marketplace.fee_percent")
                .await?,
            duration_hours: setting_milli(
                transaction,
                universe_id,
                "marketplace.listing_duration_hours",
            )
            .await?
                / 1_000,
            ratio_factor_milli: setting_milli(
                transaction,
                universe_id,
                "marketplace.max_ratio_factor",
            )
            .await?,
            max_open: setting_milli(transaction, universe_id, "marketplace.max_open_listings")
                .await?
                / 1_000,
            per_hour: setting_milli(transaction, universe_id, "marketplace.listings_per_hour")
                .await?
                / 1_000,
        })
    }
}

/// Thousandths of a number. Missing or malformed is an error, never a silent
/// default.
async fn setting_milli(
    transaction: &Transaction<'_>,
    universe_id: i64,
    key: &str,
) -> MarketResult<i64> {
    transaction
        .query_opt(
            "SELECT CASE WHEN current_value ~ '^[0-9]{1,12}([.][0-9]{1,3}0*)?$'
                         THEN (current_value::NUMERIC * 1000)::BIGINT END AS milli
             FROM (SELECT COALESCE(active_event_rules(u.id) ->> p.parameter_key,u.game_settings ->> p.parameter_key,p.current_value) AS current_value
                   FROM config_parameters p JOIN universes u ON u.id=$2
                   WHERE p.parameter_key=$1 AND p.retired_at IS NULL) effective",
            &[&key, &universe_id],
        )
        .await?
        .and_then(|row| row.get::<_, Option<i64>>("milli"))
        .ok_or_else(|| MarketError::Database(format!("setting {key} is missing or malformed")))
}

/// What the player explicitly approved. Zero means publishing a new listing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketMatchReview {
    pub expected_listing_id: i64,
    pub max_fee: i64,
    pub max_fuel: i64,
}

impl MarketListingRow {
    /// Fee in the offered resource and fuel in deuterium for this side only.
    pub fn match_costs(&self, user_id: i32) -> (i64, i64) {
        if self.seller_id == user_id {
            (self.fee_amount, self.fuel_reserved)
        } else {
            (
                0,
                self.payment.as_ref().map_or(0, |fleet| fleet.fuel_consumed),
            )
        }
    }
}

/// Whether to keep what a transaction did, or only to learn what it would do.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Commit,
    Quote,
}

impl Database {
    /// Reserve the goods and publish the listing.
    pub async fn create_market_listing(
        &self,
        user_id: i32,
        input: &MarketListingInput,
    ) -> MarketResult<MarketListingRow> {
        self.list_goods(user_id, input, Outcome::Commit).await
    }

    /// The listing as it would be made now, with its fee and fuel (MKT-009), or
    /// why it would be refused. Changes nothing.
    pub async fn quote_market_listing(
        &self,
        user_id: i32,
        input: &MarketListingInput,
    ) -> MarketResult<MarketListingRow> {
        let input = MarketListingInput {
            command_id: quote_command(),
            ..input.clone()
        };
        self.list_goods(user_id, &input, Outcome::Quote).await
    }

    /// Launch both deliveries (MKT-004). Exactly one buyer can succeed.
    pub async fn accept_market_listing(
        &self,
        user_id: i32,
        input: &MarketAcceptInput,
    ) -> MarketResult<MarketListingRow> {
        self.agree(user_id, input, Outcome::Commit).await
    }

    /// The trade as it would be made now, with both arrival times and the
    /// buyer's fuel, or why it would be refused. Changes nothing.
    pub async fn quote_market_acceptance(
        &self,
        user_id: i32,
        input: &MarketAcceptInput,
    ) -> MarketResult<MarketListingRow> {
        let input = MarketAcceptInput {
            command_id: quote_command(),
            ..input.clone()
        };
        self.agree(user_id, &input, Outcome::Quote).await
    }

    /// Choose an exact reciprocal offer or publish. Quotes and commits run the
    /// existing settlement code unchanged in a savepoint. Only commit the
    /// outer transaction when both the selected trade and costs are approved.
    pub async fn auto_match_market(
        &self,
        user_id: i32,
        input: &MarketListingInput,
        review: Option<MarketMatchReview>,
    ) -> MarketResult<MarketListingRow> {
        let mut input = input.clone();
        if review.is_none() {
            input.command_id = quote_command();
        }
        check_command(&input.command_id)?;
        input.ships.check()?;
        let offered = input
            .offered_resource
            .parse::<Resource>()
            .map_err(MarketError::Invalid)?;
        let wanted = input
            .wanted_resource
            .parse::<Resource>()
            .map_err(MarketError::Invalid)?;
        let mut client = self.pool.get().await?;
        let mut tx = client.transaction().await?;
        let universe = universe_of(&tx, user_id).await?;
        let mut signature = None;
        if let Some(approval) = review {
            if approval.expected_listing_id < 0 || approval.max_fee < 0 || approval.max_fuel < 0 {
                return Err(MarketError::Invalid("Invalid trade quote".into()));
            }
            // Serialize concurrent replays even if they specify different terms.
            tx.execute(
                "SELECT pg_advisory_xact_lock(hashtextextended($1,0))",
                &[&format!("market-request:{user_id}:{}", input.command_id)],
            )
            .await?;
            let fingerprint = Sha256::digest(format!(
                "{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
                input.planet_id,
                offered.as_str(),
                input.offered_amount,
                wanted.as_str(),
                input.wanted_amount,
                input.ships.small_cargo,
                input.ships.large_cargo,
                approval.expected_listing_id,
                approval.max_fee,
                approval.max_fuel
            ))
            .to_vec();
            let earlier = tx
                .query_opt(
                    "SELECT id, CASE WHEN seller_id = $1 THEN auto_seller_fingerprint
                                 ELSE auto_buyer_fingerprint END AS signature
                 FROM market_listings WHERE universe_id = $3
                   AND ((seller_id = $1 AND command_id = $2)
                        OR (buyer_id = $1 AND buyer_command_id = $2
                            AND auto_buyer_fingerprint IS NOT NULL))
                 ORDER BY auto_buyer_fingerprint IS NOT NULL DESC LIMIT 1",
                    &[&user_id, &input.command_id, &universe],
                )
                .await?;
            if let Some(old) = earlier {
                if old.get::<_, Option<&[u8]>>("signature") != Some(fingerprint.as_slice()) {
                    return Err(MarketError::Conflict(
                        "This commandId was used for another listing",
                    ));
                }
                return read_listing(&tx, old.get("id")).await;
            }
            signature = Some(fingerprint);
        }
        let mut pair = [
            (offered.as_str(), input.offered_amount),
            (wanted.as_str(), input.wanted_amount),
        ];
        pair.sort_unstable();
        tx.execute(
            "SELECT pg_advisory_xact_lock(hashtextextended($1,0))",
            &[&format!("market-pair:{universe}:{pair:?}")],
        )
        .await?;
        let candidate = tx
            .query_opt(
                "SELECT listing.id FROM market_listings AS listing
             WHERE listing.universe_id=$1 AND listing.status='open' AND listing.seller_id<>$2
               AND listing.offered_resource=$3 AND listing.offered_amount=$4
               AND listing.wanted_resource=$5 AND listing.wanted_amount=$6
               AND listing.id IN (SELECT market_open_listings($2,$3,$5,$4,$4))
               AND NOT player_has_blocked($2,listing.seller_id,'invitations')
               AND NOT player_has_blocked(listing.seller_id,$2,'invitations')
             ORDER BY listing.created_at,listing.id LIMIT 1 FOR UPDATE OF listing",
                &[
                    &universe,
                    &user_id,
                    &wanted.as_str(),
                    &input.wanted_amount,
                    &offered.as_str(),
                    &input.offered_amount,
                ],
            )
            .await?
            .map(|row| row.get::<_, i64>("id"));
        let stale = MarketError::Conflict("The trade quote has changed. Request a new quote");
        if review.is_some_and(|approved| approved.expected_listing_id != candidate.unwrap_or(0)) {
            return Err(stale);
        }
        let work = tx.transaction().await?;
        let listing = if let Some(listing_id) = candidate {
            let buy = MarketAcceptInput {
                command_id: input.command_id.clone(),
                listing_id,
                planet_id: input.planet_id,
                ships: input.ships,
            };
            Self::agree_in(work, user_id, &buy, Outcome::Commit).await?
        } else {
            Self::list_goods_in(work, user_id, &input, Outcome::Commit).await?
        };
        if let Some(approval) = review {
            let (fee, fuel) = listing.match_costs(user_id);
            if fee > approval.max_fee || fuel > approval.max_fuel {
                return Err(stale);
            }
            let sql = if candidate.is_some() {
                "UPDATE market_listings SET auto_buyer_fingerprint=$2 WHERE id=$1"
            } else {
                "UPDATE market_listings SET auto_seller_fingerprint=$2 WHERE id=$1"
            };
            tx.execute(sql, &[&listing.id, &signature]).await?;
            tx.commit().await?;
        } else {
            tx.rollback().await?;
        }
        Ok(listing)
    }

    async fn list_goods(
        &self,
        user_id: i32,
        input: &MarketListingInput,
        outcome: Outcome,
    ) -> MarketResult<MarketListingRow> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        Self::list_goods_in(transaction, user_id, input, outcome).await
    }

    async fn list_goods_in(
        transaction: Transaction<'_>,
        user_id: i32,
        input: &MarketListingInput,
        outcome: Outcome,
    ) -> MarketResult<MarketListingRow> {
        check_command(&input.command_id)?;
        input.ships.check()?;
        let resource = |name: &str| name.parse::<Resource>().map_err(MarketError::Invalid);
        let terms = Terms {
            offered: resource(&input.offered_resource)?,
            offered_amount: input.offered_amount,
            wanted: resource(&input.wanted_resource)?,
            wanted_amount: input.wanted_amount,
        };
        let universe_id = universe_of(&transaction, user_id).await?;
        let site = delivery_site(user_id, universe_id, input.planet_id);
        // The lock on the account makes the limits below hold for simultaneous
        // listings.
        let account = lock_launch_account(&transaction, &site).await?;
        require_verified(&transaction, user_id).await?;
        if let Some(row) = transaction
            .query_opt(
                "SELECT id, COALESCE(original_wanted_amount, wanted_amount) AS original
                 FROM market_listings WHERE seller_id = $1 AND command_id = $2",
                &[&user_id, &input.command_id],
            )
            .await?
        {
            let listing = read_listing(&transaction, row.get("id")).await?;
            return if same_listing(&listing, input, row.get("original")) {
                Ok(listing)
            } else {
                Err(MarketError::Conflict(
                    "This commandId was used for another listing",
                ))
            };
        }
        require_trading_age(&transaction, user_id).await?;
        let settings = MarketSettings::load(&transaction, universe_id).await?;
        terms
            .check(settings.ratio_factor_milli)
            .map_err(|error| MarketError::Invalid(error.to_string()))?;
        let config = load_fleet_server_config(&transaction, universe_id).await?;
        ensure_listing_limits(&transaction, user_id, &settings).await?;
        lock_planet(&transaction, user_id, input.planet_id, None).await?;
        ensure_not_under_attack(&transaction, input.planet_id).await?;
        let source = lock_source_location(&transaction, &site, &account).await?;

        let fee_amount = fee(terms.offered_amount, settings.fee_percent_milli);
        let plan = plan_delivery(
            FleetMissionType::Trade,
            &account,
            &config,
            input.ships,
            &source.coordinates,
            &farthest_place(&source.coordinates, &config),
            &cargo_of(terms.offered, terms.offered_amount),
        )?;
        // The fee is not loaded; it leaves the game when a buyer accepts.
        let taken = cargo_of(
            terms.offered,
            terms
                .offered_amount
                .checked_add(fee_amount)
                .ok_or_else(|| MarketError::Invalid("The amount is too large".to_string()))?,
        );
        let ships = input.ships.by_type();
        ensure_source_inventory(&source, &ships)?;
        ensure_source_resources(&source, &taken, plan.fuel_required)?;
        deduct_launch_inventory(&transaction, &source, &ships, &taken, plan.fuel_required).await?;
        let listing_id = transaction
            .query_one(
                "INSERT INTO market_listings
                    (universe_id, seller_id, planet_id, command_id,
                     offered_resource, offered_amount, wanted_resource, wanted_amount,
                     fee_amount, fuel_reserved, small_cargo, large_cargo, price_milli,
                     created_at, expires_at)
                 SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13,
                        moment.now, moment.now + $14::BIGINT * INTERVAL '1 hour'
                 FROM (SELECT clock_timestamp() AS now) AS moment
                 RETURNING id",
                &[
                    &universe_id,
                    &user_id,
                    &input.planet_id,
                    &input.command_id,
                    &terms.offered.as_str(),
                    &terms.offered_amount,
                    &terms.wanted.as_str(),
                    &terms.wanted_amount,
                    &fee_amount,
                    &plan.fuel_required,
                    &input.ships.small_cargo,
                    &input.ships.large_cargo,
                    &terms.price_milli(),
                    &settings.duration_hours,
                ],
            )
            .await?
            .get::<_, i64>("id");
        let listing = read_listing(&transaction, listing_id).await?;
        finish(transaction, outcome).await?;
        Ok(listing)
    }

    async fn agree(
        &self,
        user_id: i32,
        input: &MarketAcceptInput,
        outcome: Outcome,
    ) -> MarketResult<MarketListingRow> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        Self::agree_in(transaction, user_id, input, outcome).await
    }

    async fn agree_in(
        transaction: Transaction<'_>,
        user_id: i32,
        input: &MarketAcceptInput,
        outcome: Outcome,
    ) -> MarketResult<MarketListingRow> {
        check_command(&input.command_id)?;
        input.ships.check()?;
        let universe_id = universe_of(&transaction, user_id).await?;
        // Every other buyer waits here and then finds the listing taken.
        let listing = lock_listing(&transaction, input.listing_id, universe_id).await?;
        if listing.status != "open" {
            if listing.buyer_id == Some(user_id)
                && listing.buyer_command_id.as_deref() == Some(input.command_id.as_str())
            {
                return read_listing(&transaction, listing.id).await;
            }
            return Err(MarketError::Gone);
        }
        if listing.expired {
            return Err(MarketError::Gone);
        }
        if listing.seller_id == user_id {
            return Err(MarketError::Conflict("This is your own listing"));
        }
        lock_players(&transaction, &[user_id, listing.seller_id]).await?;
        let buyer_site = delivery_site(user_id, universe_id, input.planet_id);
        let buyer = lock_launch_account(&transaction, &buyer_site).await?;
        require_verified(&transaction, user_id).await?;
        require_trading_age(&transaction, user_id).await?;
        // A newly tightened limit can also affect the owner of an existing
        // listing. Do not disclose the seller's registration time.
        if crate::account_age::wait(&transaction, listing.seller_id, crate::account_age::TRADE)
            .await?
            .is_some()
        {
            return Err(MarketError::Conflict("The seller cannot trade at present"));
        }
        if either_has_blocked(&transaction, user_id, listing.seller_id).await? {
            return Err(MarketError::Conflict(
                "Trade with this player is not possible",
            ));
        }
        let config = load_fleet_server_config(&transaction, universe_id).await?;

        let seller_planet =
            match lock_both_planets(&transaction, &listing, &buyer, input.planet_id).await? {
                Some(planet_id) => planet_id,
                None => {
                    // The planet that would send the goods is gone.
                    return give_up_listing(transaction, &listing, outcome).await;
                }
            };
        let seller_site = delivery_site(listing.seller_id, universe_id, seller_planet);
        let seller = match lock_launch_account(&transaction, &seller_site).await {
            Ok(seller) => seller,
            // The listing comes back into view, or the clean-up ends it.
            Err(FleetWriteError::Restricted | FleetWriteError::VacationMode) => {
                return Err(MarketError::Conflict("The seller cannot trade at present"));
            }
            Err(error) => return Err(error.into()),
        };
        let buyer_place = lock_source_location(&transaction, &buyer_site, &buyer).await?;
        // The seller's delivery was promised when the listing was made. It leaves
        // without a free slot, and counts from then on.
        ensure_fleet_slots(&transaction, &buyer, &buyer_place, &config).await?;
        let seller_place = lock_source_location(&transaction, &seller_site, &seller).await?;

        // Settings or drives may have changed since the listing was made.
        let goods = cargo_of(listing.offered, listing.offered_amount);
        let goods_plan = plan_delivery(
            FleetMissionType::Trade,
            &seller,
            &config,
            listing.ships,
            &seller_place.coordinates,
            &buyer_place.coordinates,
            &goods,
        );
        let goods_plan = match goods_plan {
            Ok(plan)
                if plan.fuel_required
                    <= listing.fuel_reserved.saturating_add(seller_place.deuterium) =>
            {
                plan
            }
            Ok(_) | Err(FleetWriteError::Invalid(_)) => {
                return give_up_listing(transaction, &listing, outcome).await;
            }
            Err(error) => return Err(error.into()),
        };
        let payment = cargo_of(listing.wanted, listing.wanted_amount);
        let payment_plan = plan_delivery(
            FleetMissionType::Trade,
            &buyer,
            &config,
            input.ships,
            &buyer_place.coordinates,
            &seller_place.coordinates,
            &payment,
        )?;
        let ships = input.ships.by_type();
        ensure_source_inventory(&buyer_place, &ships)?;
        ensure_source_resources(&buyer_place, &payment, payment_plan.fuel_required)?;
        deduct_launch_inventory(
            &transaction,
            &buyer_place,
            &ships,
            &payment,
            payment_plan.fuel_required,
        )
        .await?;
        add_resources(
            &transaction,
            "planets",
            seller_planet,
            0,
            0,
            listing.fuel_reserved - goods_plan.fuel_required,
        )
        .await
        .map_err(MarketError::Database)?;

        let departure = launch_time(&transaction).await?;
        let (goods_fleet, _) = launch_delivery(
            &transaction,
            &NewDelivery {
                mission_type: FleetMissionType::Trade,
                account: &seller,
                source: &seller_place,
                target: Some(&buyer_place),
                target_coordinates: buyer_place.coordinates.clone(),
                ships: listing.ships,
                cargo: goods,
                plan: &goods_plan,
                departure,
            },
        )
        .await?;
        let (payment_fleet, _) = launch_delivery(
            &transaction,
            &NewDelivery {
                mission_type: FleetMissionType::Trade,
                account: &buyer,
                source: &buyer_place,
                target: Some(&seller_place),
                target_coordinates: seller_place.coordinates.clone(),
                ships: input.ships,
                cargo: payment,
                plan: &payment_plan,
                departure,
            },
        )
        .await?;
        transaction
            .execute(
                "UPDATE market_listings
                 SET status = 'under_way', buyer_id = $2, buyer_planet_id = $3,
                     buyer_command_id = $4, accepted_at = clock_timestamp(),
                     goods_fleet_id = $5, payment_fleet_id = $6,
                     seller_score = $7, buyer_score = $8
                 WHERE id = $1",
                &[
                    &listing.id,
                    &user_id,
                    &input.planet_id,
                    &input.command_id,
                    &goods_fleet,
                    &payment_fleet,
                    &seller.score,
                    &buyer.score,
                ],
            )
            .await?;
        tell_trader(
            &transaction,
            listing.seller_id,
            listing.id,
            "trade_offer",
            "listing_accepted",
        )
        .await?;
        let trade = read_listing(&transaction, listing.id).await?;
        finish(transaction, outcome).await?;
        Ok(trade)
    }

    /// Only before acceptance. Everything reserved goes back at once.
    pub async fn cancel_market_listing(
        &self,
        user_id: i32,
        listing_id: i64,
    ) -> MarketResult<MarketListingRow> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let universe_id = universe_of(&transaction, user_id).await?;
        let listing = lock_listing(&transaction, listing_id, universe_id).await?;
        if listing.seller_id != user_id {
            return Err(MarketError::Forbidden("This is not your listing"));
        }
        match (listing.status.as_str(), listing.end_reason.as_deref()) {
            ("open", _) => {}
            // The same request again.
            ("cancelled", Some("seller")) => return read_listing(&transaction, listing_id).await,
            _ => return Err(MarketError::Gone),
        }
        let held = transaction
            .query_opt(
                "SELECT maintenance_notice FROM universes WHERE id = $1 AND state = 'maintenance'",
                &[&universe_id],
            )
            .await?;
        if let Some(universe) = held {
            return Err(MarketError::UniverseNotOnline(Box::new(
                UniversePlayAccess::Maintenance {
                    notice: universe.get("maintenance_notice"),
                },
            )));
        }
        end_listing(&transaction, &listing, "cancelled", "seller").await?;
        let row = read_listing(&transaction, listing_id).await?;
        transaction.commit().await?;
        Ok(row)
    }

    /// End listings that are over: expired, or of a seller who is banned or
    /// erased, or in a universe that will be merged. Listings of a universe in
    /// maintenance wait. Any number of workers
    /// may do this at once.
    pub async fn end_due_market_listings(&self) -> MarketResult<MarketSweep> {
        let mut client = self.pool.get().await?;
        let mut sweep = MarketSweep::default();
        let mut last_id = 0_i64;
        for _ in 0..SWEEP_LIMIT {
            let transaction = client.transaction().await?;
            let due = transaction
                .query_opt(
                    "SELECT id, universe_id, market_trader_is_gone(seller_id) AS gone,
                            universe_is_landing(universe_id) AS landing
                     FROM market_listings
                     WHERE id > $1 AND status = 'open'
                       AND (expires_at <= clock_timestamp() OR market_trader_is_gone(seller_id)
                            OR universe_is_landing(universe_id))
                       AND NOT universe_is_held(universe_id)
                     ORDER BY id LIMIT 1
                     FOR UPDATE SKIP LOCKED",
                    &[&last_id],
                )
                .await?;
            let Some(due) = due else {
                break;
            };
            last_id = due.get("id");
            let ended = async {
                let listing = lock_listing(&transaction, last_id, due.get("universe_id")).await?;
                let (gone, landing) = (due.get::<_, bool>("gone"), due.get::<_, bool>("landing"));
                // Without another reason it was found because its time is over.
                // The clock may have stepped back since.
                let (status, reason) = if listing.expired || !(gone || landing) {
                    ("expired", "time")
                } else if gone {
                    ("cancelled", "seller_unavailable")
                } else {
                    ("cancelled", "universe_merge")
                };
                end_listing(&transaction, &listing, status, reason).await?;
                Ok::<_, MarketError>(status)
            }
            .await;
            // One listing that cannot be returned must not stop the others. It
            // stays open, with everything it holds.
            match ended {
                Ok(status) => {
                    transaction.commit().await?;
                    if status == "expired" {
                        sweep.expired += 1;
                    } else {
                        sweep.cancelled += 1;
                    }
                }
                Err(error) => {
                    transaction.rollback().await?;
                    sweep.errors.push(format!("listing {last_id}: {error}"));
                }
            }
        }
        Ok(sweep)
    }

    /// Count and page the same visible snapshot, even for an empty page.
    pub async fn market_listings(
        &self,
        user_id: i32,
        filter: &MarketFilter,
    ) -> MarketResult<(Vec<MarketListingRow>, i64)> {
        let page_size = filter.page_size.clamp(1, MARKET_PAGE_MAX);
        let offset = filter
            .page
            .max(1)
            .saturating_sub(1)
            .saturating_mul(page_size);
        let key = match filter.sort {
            MarketSort::Created => "l.created_at",
            MarketSort::Seller => "lower(s.username)",
            MarketSort::Place => "ROW(p.galaxy,p.system,p.position)",
            MarketSort::Offered => "l.offered_amount",
            MarketSort::Wanted => "l.wanted_amount",
            MarketSort::Price => "l.price_milli",
            MarketSort::Expires => "l.expires_at",
            MarketSort::Own => "(l.seller_id = $1)",
        };
        let direction = match filter.direction {
            MarketDirection::Asc => "ASC",
            MarketDirection::Desc => "DESC",
        };
        let client = self.pool.get().await?;
        let rows = client
            .query(
                &format!(
                    "WITH matches AS (
                     SELECT l.id, {key} AS sort_key
                     FROM market_open_listings($1,$2,$3,$4,$5) AS visible(id)
                     JOIN market_listings l ON l.id = visible.id
                     JOIN users s ON s.id = l.seller_id
                     LEFT JOIN planets p ON p.id = l.planet_id
                     WHERE ($6::bigint IS NULL OR l.wanted_amount >= $6)
                       AND ($7::bigint IS NULL OR l.wanted_amount <= $7)
                       AND ($8::bigint IS NULL OR l.price_milli >= $8)
                       AND ($9::bigint IS NULL OR l.price_milli <= $9)
                       AND ($10::int IS NULL OR p.galaxy = $10)
                       AND ($11::int IS NULL OR p.system = $11)
                       AND ($12::text IS NULL OR strpos(lower(s.username),lower($12)) > 0)
                       AND (NOT $13::boolean OR l.seller_id <> $1)
                       AND ($14::int IS NULL OR l.expires_at <= now() + make_interval(hours => $14))
                 ), page AS (
                     SELECT * FROM matches
                     ORDER BY sort_key {direction}, id {direction} LIMIT $15 OFFSET $16
                 )
                 SELECT counts.total, details.*
                 FROM (SELECT count(*) AS total FROM matches) counts
                 LEFT JOIN page ON true
                 LEFT JOIN ({LISTING_SELECT}) details ON details.id = page.id
                 ORDER BY page.sort_key {direction}, page.id {direction}"
                ),
                &[
                    &user_id,
                    &filter.offered_resource,
                    &filter.wanted_resource,
                    &filter.min_amount,
                    &filter.max_amount,
                    &filter.min_wanted,
                    &filter.max_wanted,
                    &filter.min_price,
                    &filter.max_price,
                    &filter.galaxy,
                    &filter.system,
                    &filter.seller,
                    &filter.hide_own,
                    &filter.expires_within,
                    &page_size,
                    &offset,
                ],
            )
            .await?;
        let total = rows[0].get("total");
        let listings = rows
            .iter()
            .filter(|row| row.get::<_, Option<i64>>("id").is_some())
            .map(map_listing)
            .collect();
        Ok((listings, total))
    }

    /// One listing. Those that are no longer open are shown to both sides only.
    pub async fn market_listing(
        &self,
        user_id: i32,
        listing_id: i64,
    ) -> MarketResult<MarketListingRow> {
        let client = self.pool.get().await?;
        client
            .query_opt(
                &format!(
                    "{LISTING_SELECT}
                     WHERE listing.id = $2
                       AND listing.universe_id = (SELECT universe_id FROM users WHERE id = $1)
                       AND (listing.status = 'open' OR $1 IN (listing.seller_id, listing.buyer_id))"
                ),
                &[&user_id, &listing_id],
            )
            .await?
            .as_ref()
            .map(map_listing)
            .ok_or(MarketError::NotFound("Listing"))
    }

    /// The caller's own open listings, newest first.
    pub async fn own_market_listings(&self, user_id: i32) -> MarketResult<Vec<MarketListingRow>> {
        let client = self.pool.get().await?;
        let rows = client
            .query(
                &format!(
                    "{LISTING_SELECT}
                     WHERE listing.seller_id = $1 AND listing.status = 'open'
                     ORDER BY listing.created_at DESC, listing.id DESC"
                ),
                &[&user_id],
            )
            .await?;
        Ok(rows.iter().map(map_listing).collect())
    }

    /// Running trades and everything that has ended, bought or sold, newest
    /// first (MKT-012). `before` continues after the last id of a page.
    pub async fn market_history(
        &self,
        user_id: i32,
        before: Option<i64>,
        limit: i64,
    ) -> MarketResult<Vec<MarketListingRow>> {
        let client = self.pool.get().await?;
        let rows = client
            .query(
                &format!(
                    "{LISTING_SELECT}
                     WHERE (listing.seller_id = $1 OR listing.buyer_id = $1)
                       AND listing.status <> 'open'
                       AND {}
                     ORDER BY listing.created_at DESC, listing.id DESC LIMIT $3",
                    crate::older_than("market_listings", "listing.", "created_at", "$2::BIGINT")
                ),
                &[&user_id, &before, &limit.clamp(1, MARKET_PAGE_MAX)],
            )
            .await?;
        Ok(rows.iter().map(map_listing).collect())
    }
}

/// Whether a planet has an open listing or is one end of a running trade. Such
/// a planet cannot be abandoned (PLN-009). Ask with the owner's row locked.
pub async fn planet_has_open_trade<C>(client: &C, planet_id: i32) -> MarketResult<bool>
where
    C: GenericClient + Sync,
{
    Ok(client
        .query_one(
            "SELECT EXISTS (
                 SELECT 1 FROM market_listings
                 WHERE status IN ('open', 'under_way')
                   AND (planet_id = $1 OR buyer_planet_id = $1)
             ) AS found",
            &[&planet_id],
        )
        .await?
        .get("found"))
}

// ---------------------------------------------------------------------------
// Rules
// ---------------------------------------------------------------------------

fn quote_command() -> String {
    format!("quote-{:032x}", rand::random::<u128>())
}

fn check_command(command_id: &str) -> MarketResult<()> {
    if command_id.is_empty()
        || command_id.len() > COMMAND_ID_MAX_BYTES
        || command_id.chars().any(char::is_control)
    {
        return Err(MarketError::Invalid(format!(
            "commandId must have 1 to {COMMAND_ID_MAX_BYTES} characters"
        )));
    }
    Ok(())
}

async fn finish(
    transaction: deadpool_postgres::Transaction<'_>,
    outcome: Outcome,
) -> MarketResult<()> {
    match outcome {
        Outcome::Commit => transaction.commit().await?,
        Outcome::Quote => transaction.rollback().await?,
    }
    Ok(())
}

fn cargo_of(resource: Resource, amount: i64) -> Resources {
    let [metal, crystal, deuterium] = resource.amounts(amount);
    Resources::new(metal, crystal, deuterium)
}

/// The buyer is not known yet, so a listing reserves the fuel for the longest
/// flight there is. Distance grows with each coordinate's difference, so that
/// flight ends in a corner of the map.
fn farthest_place(origin: &Coordinates, config: &FleetServerConfig) -> Coordinates {
    let rules = &config.rules;
    let mut farthest = origin.clone();
    for galaxy in [1, rules.max_galaxies] {
        for system in [1, rules.max_systems] {
            for position in [1, rules.max_positions] {
                let corner = Coordinates::new(galaxy, system, position);
                if flight_distance(origin, &corner) > flight_distance(origin, &farthest) {
                    farthest = corner;
                }
            }
        }
    }
    farthest
}

async fn universe_of(transaction: &Transaction<'_>, user_id: i32) -> MarketResult<i64> {
    transaction
        .query_opt("SELECT universe_id FROM users WHERE id = $1", &[&user_id])
        .await?
        .map(|row| row.get("universe_id"))
        .ok_or(MarketError::NotFound("Player"))
}

async fn require_trading_age(transaction: &Transaction<'_>, user_id: i32) -> MarketResult<()> {
    if let Some(wait) =
        crate::account_age::wait(transaction, user_id, crate::account_age::TRADE).await?
    {
        return Err(MarketError::AccountTooNew(wait));
    }
    Ok(())
}

async fn require_verified(transaction: &Transaction<'_>, user_id: i32) -> MarketResult<()> {
    if email_is_verified(&**transaction, user_id).await? {
        Ok(())
    } else {
        Err(MarketError::EmailUnverified)
    }
}

/// The caller holds the lock on the seller.
async fn ensure_listing_limits(
    transaction: &Transaction<'_>,
    user_id: i32,
    settings: &MarketSettings,
) -> MarketResult<()> {
    let open = transaction
        .query_one(
            "SELECT COUNT(*) AS open FROM market_listings
             WHERE seller_id = $1 AND status = 'open'",
            &[&user_id],
        )
        .await?
        .get::<_, i64>("open");
    if open >= settings.max_open {
        return Err(MarketError::Conflict("You have too many open listings"));
    }
    // Until the newest `per_hour`-th listing is an hour old.
    let wait = transaction
        .query_opt(
            "SELECT GREATEST(1, seconds_left(created_at, 3600)) AS wait
             FROM market_listings
             WHERE seller_id = $1 AND created_at > clock_timestamp() - INTERVAL '1 hour'
             ORDER BY created_at DESC, id DESC OFFSET $2 LIMIT 1",
            &[&user_id, &(settings.per_hour - 1)],
        )
        .await?;
    match wait {
        Some(row) => Err(MarketError::RateLimited {
            retry_after_seconds: row.get("wait"),
        }),
        None => Ok(()),
    }
}

/// A listing takes goods off the planet at once and can be cancelled at once.
/// Without this rule it would be a free shelter from an attack the player has
/// already been warned of.
async fn ensure_not_under_attack(
    transaction: &Transaction<'_>,
    planet_id: i32,
) -> MarketResult<()> {
    let attacked = transaction
        .query_one(
            "SELECT EXISTS (
                 SELECT 1 FROM fleets
                 WHERE target_planet_id = $1 AND target_kind = 'planet' AND status = 'outbound'
                   AND mission_type IN ('attack', 'acs_attack', 'acs_join')
             ) AS attacked",
            &[&planet_id],
        )
        .await?
        .get::<_, bool>("attacked");
    if attacked {
        return Err(MarketError::Conflict(
            "Goods cannot be listed while a hostile fleet approaches this planet",
        ));
    }
    Ok(())
}

/// In either direction. The refusal does not say who blocked whom (MSG-005).
async fn either_has_blocked(
    transaction: &Transaction<'_>,
    one: i32,
    other: i32,
) -> MarketResult<bool> {
    Ok(
        player_has_blocked(&**transaction, one, other, BlockArea::Invitations).await?
            || player_has_blocked(&**transaction, other, one, BlockArea::Invitations).await?,
    )
}

/// Lock and settle both planets, in the order of their ids. `None` if the
/// seller no longer has the planet of the listing.
async fn lock_both_planets(
    transaction: &Transaction<'_>,
    listing: &LockedListing,
    buyer: &AccountState,
    buyer_planet: i32,
) -> MarketResult<Option<i32>> {
    let owned = transaction
        .query_opt(
            "SELECT id FROM planets WHERE id = $1 AND user_id = $2 AND universe_id = $3",
            &[&listing.planet_id, &listing.seller_id, &buyer.universe_id],
        )
        .await?
        .map(|row| row.get::<_, i32>("id"));
    let mut planets = vec![(buyer_planet, buyer.user_id)];
    planets.extend(owned.map(|planet| (planet, listing.seller_id)));
    planets.sort_unstable();
    for (planet, owner) in planets {
        lock_planet(transaction, owner, planet, None).await?;
    }
    Ok(owned)
}

// ---------------------------------------------------------------------------
// Ends
// ---------------------------------------------------------------------------

/// End a listing that its seller can no longer deliver, and tell the buyer.
async fn give_up_listing<T>(
    transaction: deadpool_postgres::Transaction<'_>,
    listing: &LockedListing,
    outcome: Outcome,
) -> MarketResult<T> {
    if outcome == Outcome::Commit {
        end_listing(&transaction, listing, "cancelled", "undeliverable").await?;
    }
    finish(transaction, outcome).await?;
    Err(MarketError::Gone)
}

/// Give everything a listing holds back to the seller. The caller holds the
/// listing.
async fn end_listing(
    transaction: &Transaction<'_>,
    listing: &LockedListing,
    status: &str,
    reason: &str,
) -> MarketResult<()> {
    lock_players(transaction, &[listing.seller_id]).await?;
    let planet_id = landing_planet(transaction, listing.seller_id, listing.planet_id)
        .await?
        .ok_or_else(|| MarketError::Database("the seller has no planet".to_string()))?;
    lock_planet(transaction, listing.seller_id, planet_id, None).await?;
    let [metal, crystal, deuterium] = listing
        .offered
        .amounts(listing.offered_amount + listing.fee_amount);
    add_resources(
        transaction,
        "planets",
        planet_id,
        metal,
        crystal,
        deuterium + listing.fuel_reserved,
    )
    .await
    .map_err(MarketError::Database)?;
    add_ships(transaction, "planets", planet_id, &listing.ships.by_type())
        .await
        .map_err(MarketError::Database)?;
    transaction
        .execute(
            "UPDATE market_listings
             SET status = $2, end_reason = $3, ended_at = clock_timestamp() WHERE id = $1",
            &[&listing.id, &status, &reason],
        )
        .await?;
    if reason != "seller" {
        tell_trader(
            transaction,
            listing.seller_id,
            listing.id,
            "trade_offer",
            if status == "expired" {
                "listing_expired"
            } else {
                "listing_cancelled"
            },
        )
        .await?;
    }
    Ok(())
}

/// The preferred planet if the player still has it, or else their first.
async fn landing_planet(
    transaction: &Transaction<'_>,
    user_id: i32,
    preferred: Option<i32>,
) -> MarketResult<Option<i32>> {
    Ok(transaction
        .query_opt(
            "SELECT id FROM planets WHERE user_id = $1
             ORDER BY COALESCE(id = $2, FALSE) DESC, created_at, id LIMIT 1",
            &[&user_id, &preferred],
        )
        .await?
        .map(|row| row.get("id")))
}

async fn tell_trader(
    transaction: &Transaction<'_>,
    user_id: i32,
    listing_id: i64,
    kind: &str,
    event: &str,
) -> MarketResult<()> {
    notify(
        transaction,
        &NotificationInput {
            metadata: Some(serde_json::json!({"event": event, "listingId": listing_id})),
            ..NotificationInput::of(user_id, kind)
        },
    )
    .await
    .map(|_| ())
    .map_err(|error| MarketError::Database(error.to_string()))
}

// ---------------------------------------------------------------------------
// Arrival
// ---------------------------------------------------------------------------

/// Lock the trade of a fleet and name both sides.
pub(crate) async fn lock_trade(
    transaction: &Transaction<'_>,
    fleet_id: i32,
    players: &mut Vec<i32>,
) -> DbResult<()> {
    let row = transaction
        .query_opt(
            "SELECT seller_id, buyer_id FROM market_listings
             WHERE goods_fleet_id = $1 OR payment_fleet_id = $1
             FOR NO KEY UPDATE",
            &[&fleet_id],
        )
        .await
        .map_err(db_error_text)?
        .ok_or_else(|| "the trade of this fleet does not exist".to_string())?;
    players.push(row.get("seller_id"));
    players.extend(row.get::<_, Option<i32>>("buyer_id"));
    Ok(())
}

/// Unload one half of a trade. The other half is not touched: what the first
/// fleet delivers can be used at once (MKT-006).
pub(crate) async fn trade_fleet_arrived(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<ArrivalDisposition> {
    let trade = transaction
        .query_one(
            "SELECT id, seller_id, buyer_id, goods_fleet_id = $1 AS is_goods
             FROM market_listings WHERE goods_fleet_id = $1 OR payment_fleet_id = $1",
            &[&mission.id],
        )
        .await
        .map_err(db_error_text)?;
    let listing_id = trade.get::<_, i64>("id");
    let seller_id = trade.get::<_, i32>("seller_id");
    let buyer_id = trade.get::<_, Option<i32>>("buyer_id");
    let is_goods = trade.get::<_, Option<bool>>("is_goods") == Some(true);
    let receiver = if is_goods { buyer_id } else { Some(seller_id) };
    let site = match receiver {
        Some(receiver) => landing_planet(transaction, receiver, mission.target_planet_id)
            .await
            .map_err(|error| error.to_string())?
            .map(|planet| (receiver, planet)),
        None => None,
    };
    let cargo = [
        mission.cargo_metal,
        mission.cargo_crystal,
        mission.cargo_deuterium,
    ];
    let cargo_json = serde_json::json!({
        "metal": cargo[0], "crystal": cargo[1], "deuterium": cargo[2]
    });
    if let Some((receiver, planet_id)) = site {
        lock_planet(transaction, receiver, planet_id, None)
            .await
            .map_err(|error| format!("target planet: {error:?}"))?;
        add_resources(
            transaction,
            "planets",
            planet_id,
            cargo[0],
            cargo[1],
            cargo[2],
        )
        .await?;
        mission.leaves_with([0, 0, 0])?;
        tell_trader(
            transaction,
            receiver,
            listing_id,
            "fleet_arrived",
            "trade_delivery_received",
        )
        .await
        .map_err(|error| error.to_string())?;
    } else {
        notify_fleet_owner(
            transaction,
            mission,
            "trade_delivery_returned",
            serde_json::json!({"listingId": listing_id}),
        )
        .await?;
    }
    let delivered = site.is_some();
    let row = transaction
        .query_one(
            "UPDATE market_listings
             SET goods_delivered = CASE WHEN $3 THEN $2 ELSE goods_delivered END,
                 payment_delivered = CASE WHEN $3 THEN payment_delivered ELSE $2 END
             WHERE id = $1 AND status = 'under_way'
               AND CASE WHEN $3 THEN goods_delivered ELSE payment_delivered END IS NULL
             RETURNING goods_delivered, payment_delivered",
            &[&listing_id, &delivered, &is_goods],
        )
        .await
        .map_err(db_error_text)?;
    let halves = (
        row.get::<_, Option<bool>>("goods_delivered"),
        row.get::<_, Option<bool>>("payment_delivered"),
    );
    if let (Some(goods), Some(payment)) = halves {
        let status = if goods && payment {
            "completed"
        } else {
            "returned"
        };
        transaction
            .execute(
                "UPDATE market_listings SET status = $2, ended_at = clock_timestamp()
                 WHERE id = $1",
                &[&listing_id, &status],
            )
            .await
            .map_err(db_error_text)?;
        if status == "completed" {
            for trader in [Some(seller_id), buyer_id].into_iter().flatten() {
                tell_trader(
                    transaction,
                    trader,
                    listing_id,
                    "trade_complete",
                    "trade_completed",
                )
                .await
                .map_err(|error| error.to_string())?;
            }
        }
    }
    Ok(ArrivalDisposition::Returning(serde_json::json!({
        "mission": "trade",
        "listingId": listing_id,
        "outcome": if delivered { "delivered" } else { "turned_back" },
        "cargo": cargo_json
    })))
}

// ---------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------

struct LockedListing {
    id: i64,
    seller_id: i32,
    planet_id: Option<i32>,
    offered: Resource,
    offered_amount: i64,
    wanted: Resource,
    wanted_amount: i64,
    fee_amount: i64,
    fuel_reserved: i64,
    ships: CargoShips,
    status: String,
    end_reason: Option<String>,
    expired: bool,
    buyer_id: Option<i32>,
    buyer_command_id: Option<String>,
}

async fn lock_listing(
    transaction: &Transaction<'_>,
    listing_id: i64,
    universe_id: i64,
) -> MarketResult<LockedListing> {
    let row = transaction
        .query_opt(
            "SELECT id, seller_id, planet_id, offered_resource, offered_amount,
                    wanted_resource, wanted_amount, fee_amount, fuel_reserved,
                    small_cargo, large_cargo, status, end_reason,
                    expires_at <= clock_timestamp() AS expired, buyer_id, buyer_command_id
             FROM market_listings WHERE id = $1 AND universe_id = $2
             FOR NO KEY UPDATE",
            &[&listing_id, &universe_id],
        )
        .await?
        .ok_or(MarketError::NotFound("Listing"))?;
    let resource = |column: &str| {
        row.get::<_, String>(column)
            .parse::<Resource>()
            .map_err(MarketError::Database)
    };
    Ok(LockedListing {
        id: row.get("id"),
        seller_id: row.get("seller_id"),
        planet_id: row.get("planet_id"),
        offered: resource("offered_resource")?,
        offered_amount: row.get("offered_amount"),
        wanted: resource("wanted_resource")?,
        wanted_amount: row.get("wanted_amount"),
        fee_amount: row.get("fee_amount"),
        fuel_reserved: row.get("fuel_reserved"),
        ships: CargoShips {
            small_cargo: row.get("small_cargo"),
            large_cargo: row.get("large_cargo"),
        },
        status: row.get("status"),
        end_reason: row.get("end_reason"),
        expired: row.get("expired"),
        buyer_id: row.get("buyer_id"),
        buyer_command_id: row.get("buyer_command_id"),
    })
}

fn same_listing(listing: &MarketListingRow, input: &MarketListingInput, original: i64) -> bool {
    listing.planet_id == Some(input.planet_id)
        && listing.offered_resource == input.offered_resource
        && listing.offered_amount == input.offered_amount
        && listing.wanted_resource == input.wanted_resource
        && original == input.wanted_amount
        && listing.ships == input.ships
}

const LISTING_SELECT: &str = "SELECT listing.id, listing.seller_id,
        CASE WHEN account.privacy_erased_at IS NULL THEN account.username END AS seller_name,
        listing.planet_id, planet.galaxy, planet.system, planet.position,
        listing.offered_resource, listing.offered_amount,
        listing.wanted_resource, listing.wanted_amount, listing.price_milli,
        listing.fee_amount, listing.fuel_reserved, listing.small_cargo, listing.large_cargo,
        listing.status, listing.end_reason,
        EXTRACT(EPOCH FROM listing.created_at)::BIGINT AS created_at,
        EXTRACT(EPOCH FROM listing.repriced_at)::BIGINT AS repriced_at,
        EXTRACT(EPOCH FROM listing.expires_at)::BIGINT AS expires_at,
        EXTRACT(EPOCH FROM listing.ended_at)::BIGINT AS ended_at,
        EXTRACT(EPOCH FROM listing.accepted_at)::BIGINT AS accepted_at,
        listing.buyer_id, listing.buyer_planet_id,
        CASE WHEN buyer.privacy_erased_at IS NULL THEN buyer.username END AS buyer_name,
        listing.goods_delivered, listing.payment_delivered,
        goods.id AS goods_id, goods.fuel_consumed AS goods_fuel,
        EXTRACT(EPOCH FROM goods.arrives_at)::BIGINT AS goods_arrives_at,
        EXTRACT(EPOCH FROM goods.returns_at)::BIGINT AS goods_returns_at,
        payment.id AS payment_id, payment.fuel_consumed AS payment_fuel,
        EXTRACT(EPOCH FROM payment.arrives_at)::BIGINT AS payment_arrives_at,
        EXTRACT(EPOCH FROM payment.returns_at)::BIGINT AS payment_returns_at
     FROM market_listings AS listing
     JOIN users AS account ON account.id = listing.seller_id
     LEFT JOIN planets AS planet ON planet.id = listing.planet_id
     LEFT JOIN users AS buyer ON buyer.id = listing.buyer_id
     LEFT JOIN fleets AS goods ON goods.id = listing.goods_fleet_id
     LEFT JOIN fleets AS payment ON payment.id = listing.payment_fleet_id";

async fn read_listing(
    transaction: &Transaction<'_>,
    listing_id: i64,
) -> MarketResult<MarketListingRow> {
    Ok(map_listing(
        &transaction
            .query_one(
                &format!("{LISTING_SELECT} WHERE listing.id = $1"),
                &[&listing_id],
            )
            .await?,
    ))
}

fn map_listing(row: &tokio_postgres::Row) -> MarketListingRow {
    let delivery = |half: &str| {
        row.get::<_, Option<i32>>(format!("{half}_id").as_str())
            .map(|fleet_id| MarketDeliveryRow {
                fleet_id,
                arrives_at_unix: row.get(format!("{half}_arrives_at").as_str()),
                returns_at_unix: row.get(format!("{half}_returns_at").as_str()),
                fuel_consumed: row.get(format!("{half}_fuel").as_str()),
                delivered: row.get(format!("{half}_delivered").as_str()),
            })
    };
    MarketListingRow {
        id: row.get("id"),
        seller_id: row.get("seller_id"),
        seller_name: row.get("seller_name"),
        planet_id: row.get("planet_id"),
        planet_place: row
            .get::<_, Option<i32>>("galaxy")
            .map(|galaxy| (galaxy, row.get("system"), row.get("position"))),
        offered_resource: row.get("offered_resource"),
        offered_amount: row.get("offered_amount"),
        wanted_resource: row.get("wanted_resource"),
        wanted_amount: row.get("wanted_amount"),
        price_milli: row.get("price_milli"),
        fee_amount: row.get("fee_amount"),
        fuel_reserved: row.get("fuel_reserved"),
        ships: CargoShips {
            small_cargo: row.get("small_cargo"),
            large_cargo: row.get("large_cargo"),
        },
        status: row.get("status"),
        end_reason: row.get("end_reason"),
        created_at_unix: row.get("created_at"),
        repriced_at_unix: row.get("repriced_at"),
        expires_at_unix: row.get("expires_at"),
        ended_at_unix: row.get("ended_at"),
        buyer_id: row.get("buyer_id"),
        buyer_name: row.get("buyer_name"),
        buyer_planet_id: row.get("buyer_planet_id"),
        accepted_at_unix: row.get("accepted_at"),
        goods: delivery("goods"),
        payment: delivery("payment"),
    }
}
