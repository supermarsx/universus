//! The alliance treasury (ALL-014).
//!
//! The treasury is a station at the outermost position of a system, where no
//! planet can be: the system in which the founder lived when the alliance was
//! founded. It never moves, so every member has a real flight to it and nobody
//! can bring it closer to hide resources from an attack that is under way.
//!
//! - A deposit is cargo until its fleet arrives. Only then it is in the stock and
//!   in the ledger. If the member has left the alliance, it flies home again.
//! - A withdrawal leaves the stock, with its entry in the ledger, when it is
//!   ordered, so that two members cannot take the same resources. The member's
//!   cargo ships fly out empty, load it, and bring it home. If the member no
//!   longer has the right to it on arrival, or calls the fleet back, a `refund`
//!   puts it back.
//!
//! Lock order: the fleet, the alliance, accounts by id, planets by id.

use game_alliance::AllianceRight;
use game_fleet::{Coordinates, FleetMissionType, Resources};
use tokio_postgres::Transaction;

use super::{
    alliance_setting, lock_actor,
    members::{check_command_id, found, invalid},
    members_with_right, tell_with, AllianceError, AllianceResult, Notice,
};
use crate::fleet::arrival::set_fleet_cargo;
use crate::fleet::config::load_fleet_server_config;
use crate::fleet::launch::{
    deduct_launch_inventory, ensure_fleet_slots, ensure_source_inventory, ensure_source_resources,
    launch_time, lock_launch_account, lock_source_location,
};
use crate::fleet::notices::notify_fleet_owner;
use crate::fleet::trade::{delivery_site, launch_delivery, plan_delivery, NewDelivery};
use crate::fleet::types::{db_error_text, ArrivalDisposition, ClaimedMission, FleetWriteError};
use crate::gameplay::lock_planet;
use crate::{load_balance_settings, CargoShips, Database, DbResult, FleetSettings};

const ENTRIES_MAX: i64 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreasuryMove {
    Deposit,
    Withdrawal,
}

impl TreasuryMove {
    fn key(self) -> &'static str {
        match self {
            Self::Deposit => "deposit",
            Self::Withdrawal => "withdrawal",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreasuryMoveInput {
    /// Chosen by the caller, so that a repeated request moves nothing twice.
    pub command_id: String,
    pub planet_id: i32,
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    /// The member's own ships on that planet.
    pub ships: CargoShips,
}

/// One transport to or from the treasury.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreasuryDeliveryRow {
    pub id: i64,
    /// `deposit` or `withdrawal`.
    pub direction: String,
    /// `under_way`, `done`, `refused` or `recalled`.
    pub status: String,
    pub user_id: i32,
    /// `None` once the account is erased.
    pub username: Option<String>,
    pub planet_id: Option<i32>,
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    pub ships: CargoShips,
    pub fleet_id: i32,
    pub fuel_consumed: i64,
    pub arrives_at_unix: i64,
    pub returns_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreasuryEntryRow {
    pub id: i64,
    /// `deposit`, `withdrawal`, `payout` or `refund`.
    pub kind: String,
    pub user_id: Option<i32>,
    /// `None` once the account is erased.
    pub username: Option<String>,
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    pub metal_after: i64,
    pub crystal_after: i64,
    pub deuterium_after: i64,
    pub created_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreasuryView {
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    pub may_withdraw: bool,
    /// What the caller can still move within 24 hours, all resources together.
    pub deposit_remaining: i64,
    pub withdrawal_remaining: i64,
    /// Galaxy, system and position the fleets fly to.
    pub place: (i32, i32, i32),
    /// Transports on their way to the treasury, newest first.
    pub deliveries: Vec<TreasuryDeliveryRow>,
    /// Newest first.
    pub entries: Vec<TreasuryEntryRow>,
}

impl Database {
    /// Send a transport to the treasury. Every member may pay in; taking out
    /// needs the right to withdraw.
    pub async fn move_alliance_treasury(
        &self,
        user_id: i32,
        direction: TreasuryMove,
        input: &TreasuryMoveInput,
    ) -> AllianceResult<TreasuryDeliveryRow> {
        let command_id = check_command_id(&input.command_id)?;
        let amounts = [input.metal, input.crystal, input.deuterium];
        if amounts.iter().any(|amount| *amount < 0) {
            return Err(invalid("Amounts must not be negative"));
        }
        let total = amounts
            .iter()
            .try_fold(0_i64, |sum, amount| sum.checked_add(*amount))
            .ok_or_else(|| invalid("The amount is too large"))?;
        if total == 0 {
            return Err(invalid("Choose an amount"));
        }
        input.ships.check().map_err(refused_launch)?;
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        // The lock of the alliance makes all moves of its treasury wait for each
        // other, so the checks below hold until the commit.
        let actor = lock_actor(&transaction, user_id, None).await?;
        if direction == TreasuryMove::Withdrawal {
            actor.require(AllianceRight::WithdrawResources)?;
        }
        if let Some(delivery) = delivery_by_command(&transaction, user_id, &command_id).await? {
            let same = delivery.direction == direction.key()
                && [delivery.metal, delivery.crystal, delivery.deuterium] == amounts
                && delivery.ships == input.ships
                && delivery.planet_id == Some(input.planet_id);
            return if same {
                Ok(delivery)
            } else {
                Err(COMMAND_USED)
            };
        }
        // From before transfers travelled by fleet.
        if command_in_ledger(&transaction, user_id, &command_id).await? {
            return Err(COMMAND_USED);
        }
        let universe_id = transaction
            .query_one("SELECT universe_id FROM users WHERE id = $1", &[&user_id])
            .await?
            .get::<_, i64>("universe_id");
        let site = delivery_site(user_id, universe_id, input.planet_id);
        let account = lock_launch_account(&transaction, &site)
            .await
            .map_err(refused_launch)?;
        let remaining = remaining_today(&transaction, user_id, direction).await?;
        if total > remaining {
            return Err(AllianceError::LimitReached { remaining });
        }
        let config = load_fleet_server_config(&transaction, universe_id)
            .await
            .map_err(refused_launch)?;
        lock_planet(&transaction, user_id, input.planet_id, None).await?;
        let source = lock_source_location(&transaction, &site, &account)
            .await
            .map_err(refused_launch)?;
        let goods = Resources::new(input.metal, input.crystal, input.deuterium);
        let cargo = match direction {
            TreasuryMove::Deposit => goods.clone(),
            TreasuryMove::Withdrawal => {
                let stock = read_stock(&transaction, actor.alliance_id).await?;
                if stock
                    .iter()
                    .zip(amounts)
                    .any(|(stock, amount)| *stock < amount)
                {
                    return Err(AllianceError::InsufficientResources);
                }
                Resources::new(0, 0, 0)
            }
        };
        let target = treasury_place(&transaction, actor.alliance_id, &config.rules).await?;
        // With the goods also for a withdrawal: they must fit on the way back.
        let plan = plan_delivery(
            FleetMissionType::Treasury,
            &account,
            &config,
            input.ships,
            &source.coordinates,
            &target,
            &goods,
        )
        .map_err(refused_launch)?;
        let ships = input.ships.by_type();
        ensure_source_resources(&source, &cargo, plan.fuel_required).map_err(refused_launch)?;
        ensure_source_inventory(&source, &ships).map_err(refused_launch)?;
        ensure_fleet_slots(&transaction, &account, &source, &config)
            .await
            .map_err(refused_launch)?;
        deduct_launch_inventory(&transaction, &source, &ships, &cargo, plan.fuel_required)
            .await
            .map_err(refused_launch)?;
        if direction == TreasuryMove::Withdrawal {
            let after = change_stock(
                &transaction,
                actor.alliance_id,
                amounts.map(|amount| -amount),
            )
            .await?;
            store_entry(
                &transaction,
                actor.alliance_id,
                user_id,
                direction.key(),
                amounts,
                after,
                Some(input.planet_id),
                Some(&command_id),
            )
            .await?;
        }
        let departure = launch_time(&transaction).await.map_err(refused_launch)?;
        let (fleet_id, _) = launch_delivery(
            &transaction,
            &NewDelivery {
                mission_type: FleetMissionType::Treasury,
                account: &account,
                source: &source,
                target: None,
                target_coordinates: target,
                ships: input.ships,
                cargo,
                plan: &plan,
                departure,
            },
        )
        .await
        .map_err(refused_launch)?;
        transaction
            .execute(
                "INSERT INTO alliance_treasury_deliveries
                    (alliance_id, user_id, planet_id, command_id, fleet_id, direction,
                     metal, crystal, deuterium, small_cargo, large_cargo)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
                &[
                    &actor.alliance_id,
                    &user_id,
                    &input.planet_id,
                    &command_id,
                    &fleet_id,
                    &direction.key(),
                    &input.metal,
                    &input.crystal,
                    &input.deuterium,
                    &input.ships.small_cargo,
                    &input.ships.large_cargo,
                ],
            )
            .await?;
        let delivery = delivery_by_command(&transaction, user_id, &command_id)
            .await?
            .ok_or_else(|| {
                AllianceError::Database("treasury delivery was not stored".to_string())
            })?;
        transaction.commit().await?;
        Ok(delivery)
    }

    /// Stock and ledger, for members with the right to view them. `before`
    /// continues after the last entry of the previous page.
    pub async fn alliance_treasury(
        &self,
        user_id: i32,
        before: Option<i64>,
        limit: i64,
    ) -> AllianceResult<TreasuryView> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, None).await?;
        actor.require(AllianceRight::ViewTreasury)?;
        let [metal, crystal, deuterium] = read_stock(&transaction, actor.alliance_id).await?;
        let entries = transaction
            .query(
                &format!(
                    "SELECT entry.id, entry.kind, entry.user_id,
                            CASE WHEN account.privacy_erased_at IS NULL THEN account.username END
                                AS username,
                            entry.metal, entry.crystal, entry.deuterium,
                            entry.metal_after, entry.crystal_after, entry.deuterium_after,
                            EXTRACT(EPOCH FROM entry.created_at)::BIGINT AS created_at_unix
                     FROM alliance_treasury_entries AS entry
                     LEFT JOIN users AS account ON account.id = entry.user_id
                     WHERE entry.alliance_id = $1 AND {}
                     ORDER BY entry.created_at DESC, entry.id DESC LIMIT $3",
                    crate::older_than(
                        "alliance_treasury_entries",
                        "entry.",
                        "created_at",
                        "$2::BIGINT"
                    )
                ),
                &[&actor.alliance_id, &before, &limit.clamp(1, ENTRIES_MAX)],
            )
            .await?
            .iter()
            .map(map_entry)
            .collect();
        let deliveries = transaction
            .query(
                &format!(
                    "{DELIVERY_SELECT}
                     WHERE delivery.alliance_id = $1 AND delivery.status = 'under_way'
                     ORDER BY delivery.id DESC LIMIT $2"
                ),
                &[&actor.alliance_id, &ENTRIES_MAX],
            )
            .await?
            .iter()
            .map(map_delivery)
            .collect();
        let connection: &Transaction<'_> = &transaction;
        let rules = load_balance_settings(connection)
            .await
            .map_err(|error| AllianceError::Database(error.to_string()))?
            .fleet;
        let place = treasury_place(&transaction, actor.alliance_id, &rules).await?;
        let view = TreasuryView {
            metal,
            crystal,
            deuterium,
            may_withdraw: actor.rights.contains(&AllianceRight::WithdrawResources),
            deposit_remaining: remaining_today(&transaction, user_id, TreasuryMove::Deposit)
                .await?,
            withdrawal_remaining: remaining_today(&transaction, user_id, TreasuryMove::Withdrawal)
                .await?,
            place: (place.galaxy, place.system, place.position),
            deliveries,
            entries,
        };
        transaction.commit().await?;
        Ok(view)
    }
}

/// Divides what is left among the members of an alliance that ends, in equal
/// shares to their first planets. The first in the list also gets the rest of
/// the division. Nothing is lost while one of them has a planet.
pub(super) async fn pay_out(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    members: &[i32],
) -> AllianceResult<()> {
    let mut stock = read_stock(transaction, alliance_id).await?;
    if stock == [0, 0, 0] {
        return Ok(());
    }
    // In the order of the planets, which is the order everyone locks them in.
    let planets = transaction
        .query(
            "SELECT planet_id, user_id FROM (
                SELECT DISTINCT ON (user_id) id AS planet_id, user_id FROM planets
                WHERE user_id = ANY($1) ORDER BY user_id, created_at, id) AS homes
             ORDER BY planet_id",
            &[&members],
        )
        .await?;
    let Ok(count) = i64::try_from(planets.len()) else {
        return Ok(());
    };
    if count == 0 {
        return Ok(());
    }
    let share = stock.map(|amount| amount / count);
    let rest = stock.map(|amount| amount % count);
    for (index, row) in planets.iter().enumerate() {
        let (planet_id, user_id) = (row.get::<_, i32>("planet_id"), row.get::<_, i32>("user_id"));
        let mut amounts = share;
        if index == 0 {
            for (amount, rest) in amounts.iter_mut().zip(rest) {
                *amount += rest;
            }
        }
        if amounts == [0, 0, 0] {
            continue;
        }
        lock_planet(transaction, user_id, planet_id, None).await?;
        change_planet(transaction, planet_id, amounts).await?;
        stock = change_stock(transaction, alliance_id, amounts.map(|amount| -amount)).await?;
        store_entry(
            transaction,
            alliance_id,
            user_id,
            "payout",
            amounts,
            stock,
            Some(planet_id),
            None,
        )
        .await?;
        tell_with(
            transaction,
            &[user_id],
            &Notice {
                kind: "alliance_membership",
                event: "treasury_paid_out",
                title: "Your share of the treasury",
                message: &format!(
                    "You received {} metal, {} crystal and {} deuterium.",
                    amounts[0], amounts[1], amounts[2]
                ),
                alliance_id,
            },
            serde_json::json!({
                "metal": amounts[0], "crystal": amounts[1], "deuterium": amounts[2]
            }),
        )
        .await?;
    }
    Ok(())
}

/// Adds to the stock of a planet that is locked and brought up to date.
pub(super) async fn change_planet(
    transaction: &Transaction<'_>,
    planet_id: i32,
    [metal, crystal, deuterium]: [i64; 3],
) -> AllianceResult<()> {
    let changed = transaction
        .execute(
            "UPDATE planets
             SET metal = COALESCE(metal, 0) + $2,
                 crystal = COALESCE(crystal, 0) + $3,
                 deuterium = COALESCE(deuterium, 0) + $4
             WHERE id = $1",
            &[&planet_id, &metal, &crystal, &deuterium],
        )
        .await?;
    found(changed, "Planet")
}

async fn read_stock(transaction: &Transaction<'_>, alliance_id: i32) -> AllianceResult<[i64; 3]> {
    let row = transaction
        .query_one(
            "SELECT metal_treasury, crystal_treasury, deuterium_treasury
             FROM alliances WHERE id = $1",
            &[&alliance_id],
        )
        .await?;
    Ok([0, 1, 2].map(|column: usize| row.get(column)))
}

/// Returns the new stock. The schema refuses one below zero.
async fn change_stock(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    [metal, crystal, deuterium]: [i64; 3],
) -> AllianceResult<[i64; 3]> {
    let row = transaction
        .query_one(
            "UPDATE alliances
             SET metal_treasury = metal_treasury + $2,
                 crystal_treasury = crystal_treasury + $3,
                 deuterium_treasury = deuterium_treasury + $4
             WHERE id = $1
             RETURNING metal_treasury, crystal_treasury, deuterium_treasury",
            &[&alliance_id, &metal, &crystal, &deuterium],
        )
        .await?;
    Ok([0, 1, 2].map(|column: usize| row.get(column)))
}

#[allow(clippy::too_many_arguments)]
async fn store_entry(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    user_id: i32,
    kind: &str,
    [metal, crystal, deuterium]: [i64; 3],
    [metal_after, crystal_after, deuterium_after]: [i64; 3],
    planet_id: Option<i32>,
    command_id: Option<&str>,
) -> AllianceResult<()> {
    transaction
        .execute(
            "INSERT INTO alliance_treasury_entries
                (alliance_id, user_id, kind, metal, crystal, deuterium,
                 metal_after, crystal_after, deuterium_after, planet_id, command_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
            &[
                &alliance_id,
                &user_id,
                &kind,
                &metal,
                &crystal,
                &deuterium,
                &metal_after,
                &crystal_after,
                &deuterium_after,
                &planet_id,
                &command_id,
            ],
        )
        .await?;
    Ok(())
}

/// The limit follows the player, not the alliance: changing alliance does not
/// start it again.
async fn remaining_today(
    transaction: &Transaction<'_>,
    user_id: i32,
    direction: TreasuryMove,
) -> AllianceResult<i64> {
    let limit = alliance_setting(
        transaction,
        match direction {
            TreasuryMove::Deposit => "alliance.treasury_daily_deposit",
            TreasuryMove::Withdrawal => "alliance.treasury_daily_withdrawal",
        },
    )
    .await?;
    // A deposit has no entry before it arrives, a withdrawal has. A withdrawal
    // that was refunded still counts.
    let moved = transaction
        .query_one(
            "SELECT LEAST(COALESCE(SUM(amount), 0), 9223372036854775807)::BIGINT AS moved
             FROM (
                 SELECT metal::NUMERIC + crystal + deuterium AS amount
                 FROM alliance_treasury_entries
                 WHERE user_id = $1 AND kind = $2 AND created_at > now() - INTERVAL '24 hours'
                 UNION ALL
                 SELECT metal::NUMERIC + crystal + deuterium
                 FROM alliance_treasury_deliveries
                 WHERE user_id = $1 AND direction = $2 AND direction = 'deposit'
                   AND status = 'under_way'
             ) AS moves",
            &[&user_id, &direction.key()],
        )
        .await?
        .get::<_, i64>("moved");
    Ok(limit.saturating_sub(moved).max(0))
}

async fn command_in_ledger(
    transaction: &Transaction<'_>,
    user_id: i32,
    command_id: &str,
) -> AllianceResult<bool> {
    Ok(transaction
        .query_one(
            "SELECT EXISTS (
                 SELECT 1 FROM alliance_treasury_entries
                 WHERE user_id = $1 AND command_id = $2) AS used",
            &[&user_id, &command_id],
        )
        .await?
        .get("used"))
}

const COMMAND_USED: AllianceError =
    AllianceError::Conflict("This commandId was used for another transfer");

fn refused_launch(error: FleetWriteError) -> AllianceError {
    match error {
        FleetWriteError::NotFound => AllianceError::NotFound("Planet"),
        FleetWriteError::VacationMode => {
            AllianceError::Conflict("The treasury is closed to you while you are on vacation")
        }
        FleetWriteError::Restricted => {
            AllianceError::Forbidden("Your account cannot use the treasury")
        }
        FleetWriteError::FleetSlotsExhausted => AllianceError::Conflict("No fleet slot is free"),
        FleetWriteError::InsufficientShips => {
            AllianceError::Conflict("Not enough cargo ships on this planet")
        }
        FleetWriteError::InsufficientResources => AllianceError::InsufficientResources,
        FleetWriteError::UniverseMerging(merge) => AllianceError::UniverseMerging(merge),
        FleetWriteError::UniverseNotOnline(access) => AllianceError::UniverseNotOnline(access),
        FleetWriteError::Invalid(message) => AllianceError::Invalid(message),
        FleetWriteError::Retryable(error) => AllianceError::Retryable(error),
        other => AllianceError::Database(other.to_string()),
    }
}

/// Galaxy and system. An alliance whose founder had no planet when it was
/// founded gets its place the first time someone asks.
async fn treasury_system(
    transaction: &Transaction<'_>,
    alliance_id: i32,
) -> AllianceResult<(i32, i32)> {
    let row = transaction
        .query_opt(
            "UPDATE alliances AS alliance
             SET treasury_galaxy = COALESCE(alliance.treasury_galaxy, home.galaxy),
                 treasury_system = COALESCE(alliance.treasury_system, home.system)
             FROM (SELECT planet.galaxy, planet.system
                   FROM alliance_members AS member
                   JOIN planets AS planet ON planet.user_id = member.user_id
                   WHERE member.alliance_id = $1
                   ORDER BY member.rank, member.joined_at, member.user_id,
                            planet.created_at, planet.id
                   LIMIT 1) AS home
             WHERE alliance.id = $1
             RETURNING alliance.treasury_galaxy, alliance.treasury_system",
            &[&alliance_id],
        )
        .await?
        .ok_or(AllianceError::Conflict("No member has a planet"))?;
    Ok((row.get("treasury_galaxy"), row.get("treasury_system")))
}

/// Within the map also after a merge into a smaller universe.
async fn treasury_place(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    rules: &FleetSettings,
) -> AllianceResult<Coordinates> {
    let (galaxy, system) = treasury_system(transaction, alliance_id).await?;
    Ok(Coordinates::new(
        galaxy.min(rules.max_galaxies),
        system.min(rules.max_systems),
        rules.max_positions + 1,
    ))
}

const DELIVERY_SELECT: &str = "SELECT delivery.id, delivery.direction, delivery.status,
        delivery.user_id, delivery.planet_id,
        CASE WHEN account.privacy_erased_at IS NULL THEN account.username END AS username,
        delivery.metal, delivery.crystal, delivery.deuterium,
        delivery.small_cargo, delivery.large_cargo, delivery.fleet_id, fleet.fuel_consumed,
        EXTRACT(EPOCH FROM fleet.arrives_at)::BIGINT AS arrives_at,
        EXTRACT(EPOCH FROM fleet.returns_at)::BIGINT AS returns_at
     FROM alliance_treasury_deliveries AS delivery
     JOIN fleets AS fleet ON fleet.id = delivery.fleet_id
     JOIN users AS account ON account.id = delivery.user_id";

async fn delivery_by_command(
    transaction: &Transaction<'_>,
    user_id: i32,
    command_id: &str,
) -> AllianceResult<Option<TreasuryDeliveryRow>> {
    Ok(transaction
        .query_opt(
            &format!("{DELIVERY_SELECT} WHERE delivery.user_id = $1 AND delivery.command_id = $2"),
            &[&user_id, &command_id],
        )
        .await?
        .as_ref()
        .map(map_delivery))
}

fn map_delivery(row: &tokio_postgres::Row) -> TreasuryDeliveryRow {
    TreasuryDeliveryRow {
        id: row.get("id"),
        direction: row.get("direction"),
        status: row.get("status"),
        user_id: row.get("user_id"),
        username: row.get("username"),
        planet_id: row.get("planet_id"),
        metal: row.get("metal"),
        crystal: row.get("crystal"),
        deuterium: row.get("deuterium"),
        ships: CargoShips {
            small_cargo: row.get("small_cargo"),
            large_cargo: row.get("large_cargo"),
        },
        fleet_id: row.get("fleet_id"),
        fuel_consumed: row.get("fuel_consumed"),
        arrives_at_unix: row.get("arrives_at"),
        returns_at_unix: row.get("returns_at"),
    }
}

// ---------------------------------------------------------------------------
// The fleet at the treasury
// ---------------------------------------------------------------------------

/// Lock the alliance, disbanded or not, of an arriving treasury fleet.
pub(crate) async fn lock_treasury_of_fleet(
    transaction: &Transaction<'_>,
    fleet_id: i32,
) -> DbResult<()> {
    transaction
        .query_opt(
            "SELECT id FROM alliances
             WHERE id = (SELECT alliance_id FROM alliance_treasury_deliveries
                         WHERE fleet_id = $1)
             FOR NO KEY UPDATE",
            &[&fleet_id],
        )
        .await
        .map_err(db_error_text)?
        .map(|_| ())
        .ok_or_else(|| "the treasury order of this fleet does not exist".to_string())
}

struct Order {
    alliance_id: i32,
    user_id: i32,
    planet_id: Option<i32>,
    command_id: String,
    is_deposit: bool,
    amounts: [i64; 3],
    alliance_exists: bool,
    is_member: bool,
}

/// The order of a fleet whose alliance is locked. An error if it has ended.
async fn open_order(transaction: &Transaction<'_>, fleet_id: i32) -> AllianceResult<Order> {
    let row = transaction
        .query_opt(
            "SELECT delivery.alliance_id, delivery.user_id, delivery.planet_id,
                    delivery.command_id, delivery.direction = 'deposit' AS is_deposit,
                    delivery.metal, delivery.crystal, delivery.deuterium,
                    alliance.disbanded_at IS NULL AS alliance_exists,
                    EXISTS (SELECT 1 FROM alliance_members AS member
                            WHERE member.alliance_id = delivery.alliance_id
                              AND member.user_id = delivery.user_id) AS is_member
             FROM alliance_treasury_deliveries AS delivery
             JOIN alliances AS alliance ON alliance.id = delivery.alliance_id
             WHERE delivery.fleet_id = $1 AND delivery.status = 'under_way'
             FOR UPDATE OF delivery",
            &[&fleet_id],
        )
        .await?
        .ok_or_else(|| AllianceError::Database("the treasury order has ended".to_string()))?;
    Ok(Order {
        alliance_id: row.get("alliance_id"),
        user_id: row.get("user_id"),
        planet_id: row.get("planet_id"),
        command_id: row.get("command_id"),
        is_deposit: row.get("is_deposit"),
        amounts: [row.get("metal"), row.get("crystal"), row.get("deuterium")],
        alliance_exists: row.get("alliance_exists"),
        is_member: row.get("is_member"),
    })
}

async fn close_order(
    transaction: &Transaction<'_>,
    fleet_id: i32,
    status: &str,
) -> AllianceResult<()> {
    let changed = transaction
        .execute(
            "UPDATE alliance_treasury_deliveries
             SET status = $2, ended_at = clock_timestamp()
             WHERE fleet_id = $1 AND status = 'under_way'",
            &[&fleet_id, &status],
        )
        .await?;
    found(changed, "Treasury order")
}

async fn refund(transaction: &Transaction<'_>, order: &Order) -> AllianceResult<()> {
    let after = change_stock(transaction, order.alliance_id, order.amounts).await?;
    store_entry(
        transaction,
        order.alliance_id,
        order.user_id,
        "refund",
        order.amounts,
        after,
        order.planet_id,
        None,
    )
    .await
}

/// Unload a deposit or load a withdrawal. The fleet flies home either way.
pub(crate) async fn treasury_fleet_arrived(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<ArrivalDisposition> {
    let (order, done) = settle_order(transaction, mission.id)
        .await
        .map_err(|error| error.to_string())?;
    let (title, message, event) = match (order.is_deposit, done) {
        (true, true) => (
            "Deposit delivered",
            "Your fleet has unloaded its cargo at the treasury and is returning.",
            "treasury_deposit_delivered",
        ),
        (true, false) => (
            "Deposit refused",
            "You are no longer in the alliance. Your fleet is returning with its cargo.",
            "treasury_deposit_refused",
        ),
        (false, true) => (
            "Withdrawal collected",
            "Your fleet has loaded the resources at the treasury and is returning.",
            "treasury_withdrawal_collected",
        ),
        (false, false) => (
            "Withdrawal refused",
            "You may no longer withdraw from this treasury. Your fleet is returning empty.",
            "treasury_withdrawal_refused",
        ),
    };
    let [metal, crystal, deuterium] = order.amounts;
    let facts = serde_json::json!({
        "allianceId": order.alliance_id,
        "resources": {"metal": metal, "crystal": crystal, "deuterium": deuterium}
    });
    notify_fleet_owner(transaction, mission, title, message, event, facts).await?;
    Ok(ArrivalDisposition::Returning(serde_json::json!({
        "mission": "treasury",
        "direction": if order.is_deposit { "deposit" } else { "withdrawal" },
        "outcome": if done { "done" } else { "refused" },
        "resources": {"metal": metal, "crystal": crystal, "deuterium": deuterium}
    })))
}

async fn settle_order(
    transaction: &Transaction<'_>,
    fleet_id: i32,
) -> AllianceResult<(Order, bool)> {
    let order = open_order(transaction, fleet_id).await?;
    let no_cargo = |error: String| AllianceError::Database(error);
    let done = if order.is_deposit {
        let accepted = order.alliance_exists && order.is_member;
        if accepted {
            let after = change_stock(transaction, order.alliance_id, order.amounts).await?;
            store_entry(
                transaction,
                order.alliance_id,
                order.user_id,
                TreasuryMove::Deposit.key(),
                order.amounts,
                after,
                order.planet_id,
                Some(&order.command_id),
            )
            .await?;
            let [metal, crystal, deuterium] = order.amounts;
            transaction
                .execute(
                    "UPDATE alliance_members
                     SET metal_contributed = COALESCE(metal_contributed, 0) + $3,
                         crystal_contributed = COALESCE(crystal_contributed, 0) + $4,
                         deuterium_contributed = COALESCE(deuterium_contributed, 0) + $5,
                         last_contribution_at = CURRENT_TIMESTAMP
                     WHERE alliance_id = $1 AND user_id = $2",
                    &[
                        &order.alliance_id,
                        &order.user_id,
                        &metal,
                        &crystal,
                        &deuterium,
                    ],
                )
                .await?;
            set_fleet_cargo(transaction, fleet_id, [0, 0, 0])
                .await
                .map_err(no_cargo)?;
        }
        accepted
    } else {
        // Of an alliance that has ended nobody else can claim the resources, so
        // the fleet that was sent for them brings them home.
        let allowed = !order.alliance_exists
            || members_with_right(
                transaction,
                order.alliance_id,
                AllianceRight::WithdrawResources,
            )
            .await?
            .contains(&order.user_id);
        if allowed {
            set_fleet_cargo(transaction, fleet_id, order.amounts)
                .await
                .map_err(no_cargo)?;
        } else {
            refund(transaction, &order).await?;
        }
        allowed
    };
    close_order(transaction, fleet_id, if done { "done" } else { "refused" }).await?;
    Ok((order, done))
}

/// The owner calls a treasury fleet back. The caller holds the fleet.
pub(crate) async fn treasury_fleet_recalled(
    transaction: &Transaction<'_>,
    fleet_id: i32,
) -> Result<(), FleetWriteError> {
    lock_treasury_of_fleet(transaction, fleet_id)
        .await
        .map_err(FleetWriteError::Database)?;
    let failed = |error: AllianceError| match error {
        AllianceError::Retryable(error) => FleetWriteError::Retryable(error),
        other => FleetWriteError::Database(other.to_string()),
    };
    let order = open_order(transaction, fleet_id).await.map_err(failed)?;
    if !order.is_deposit {
        if !order.alliance_exists {
            return Err(FleetWriteError::Invalid(
                "the alliance has ended; this fleet must collect the resources".to_string(),
            ));
        }
        refund(transaction, &order).await.map_err(failed)?;
    }
    close_order(transaction, fleet_id, "recalled")
        .await
        .map_err(failed)
}

fn map_entry(row: &tokio_postgres::Row) -> TreasuryEntryRow {
    TreasuryEntryRow {
        id: row.get("id"),
        kind: row.get("kind"),
        user_id: row.get("user_id"),
        username: row.get("username"),
        metal: row.get("metal"),
        crystal: row.get("crystal"),
        deuterium: row.get("deuterium"),
        metal_after: row.get("metal_after"),
        crystal_after: row.get("crystal_after"),
        deuterium_after: row.get("deuterium_after"),
        created_at_unix: row.get("created_at_unix"),
    }
}
