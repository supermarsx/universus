//! Fleets the server launches for an agreement: both halves of a marketplace
//! trade, and transports to and from an alliance treasury.
//!
//! They obey the flight rules, use fleet slots, and keep their owner from
//! starting a vacation like any other fleet. What happens at the target belongs
//! to the agreement: `marketplace.rs` and `alliance/treasury.rs` decide it.
//!
//! Lock order: the fleet, then the listing or the alliance, then accounts by id,
//! then planets by id.

use std::collections::{BTreeMap, HashMap};

use game_fleet::movement::{plan_mission, MissionRequest};
use game_fleet::{
    AuthoritativeMissionPlan, Coordinates, FleetComposition, FleetMissionType, FleetTargetKind,
    Resources,
};
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};

use crate::cached::{Cached, Transaction};

use super::attempts::MAX_FLEET_ATTEMPTS;
use super::config::FleetServerConfig;
use super::launch::{store_fleet, AccountState, NewFleet};
use super::types::{
    db_error_text, ArrivalDisposition, ClaimedMission, FleetLaunchInput, FleetSourceKind,
    FleetWriteError, LocationState,
};
use crate::{alliance, marketplace, Database, DbResult};

/// Ships that can carry an agreed delivery.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CargoShips {
    pub small_cargo: i64,
    pub large_cargo: i64,
}

impl CargoShips {
    pub(crate) fn check(self) -> Result<(), FleetWriteError> {
        if self.small_cargo < 0 || self.large_cargo < 0 || self == Self::default() {
            return Err(FleetWriteError::Invalid(
                "choose the cargo ships that carry the goods".to_string(),
            ));
        }
        Ok(())
    }

    pub(crate) fn by_type(self) -> BTreeMap<String, i64> {
        [
            ("small_cargo", self.small_cargo),
            ("large_cargo", self.large_cargo),
        ]
        .into_iter()
        .filter(|(_, count)| *count != 0)
        .map(|(ship, count)| (ship.to_string(), count))
        .collect()
    }
}

/// Names a planet and its owner for the checks that all launches share.
pub(crate) fn delivery_site(user_id: i32, universe_id: i64, planet_id: i32) -> FleetLaunchInput {
    FleetLaunchInput {
        user_id: user_id.to_string(),
        universe_id,
        command_id: String::new(),
        mission_type: String::new(),
        source_kind: FleetSourceKind::Planet,
        origin_planet_id: planet_id.to_string(),
        origin_moon_id: None,
        target_kind: String::new(),
        target_galaxy: 0,
        target_system: 0,
        target_position: 0,
        acs_group_id: None,
        ships: BTreeMap::new(),
        cargo_metal: 0,
        cargo_crystal: 0,
        cargo_deuterium: 0,
        speed_percent: 100,
        hold_seconds: 0,
    }
}

const fn target_kind(mission_type: FleetMissionType) -> FleetTargetKind {
    match mission_type {
        FleetMissionType::Treasury => FleetTargetKind::ExpeditionSlot,
        _ => FleetTargetKind::Planet,
    }
}

/// Fuel and flight time at full speed. Refuses cargo that does not fit beside
/// the fuel.
pub(crate) fn plan_delivery(
    mission_type: FleetMissionType,
    account: &AccountState,
    config: &FleetServerConfig,
    ships: CargoShips,
    origin: &Coordinates,
    target: &Coordinates,
    cargo: &Resources,
) -> Result<AuthoritativeMissionPlan, FleetWriteError> {
    let composition =
        FleetComposition::from_map(ships.by_type().into_iter().collect::<HashMap<_, _>>());
    plan_mission(
        MissionRequest {
            mission_type,
            target_kind: target_kind(mission_type),
            origin,
            target,
            composition: &composition,
            cargo,
        },
        account.drives,
        config.movement(100, 0),
    )
    .map(|plan| plan.base)
    .map_err(|error| FleetWriteError::Invalid(error.0))
}

pub(crate) struct NewDelivery<'a> {
    pub(crate) mission_type: FleetMissionType,
    pub(crate) account: &'a AccountState,
    pub(crate) source: &'a LocationState,
    /// `None` for a treasury, which is not on a planet.
    pub(crate) target: Option<&'a LocationState>,
    pub(crate) target_coordinates: Coordinates,
    pub(crate) ships: CargoShips,
    /// Aboard on the way out.
    pub(crate) cargo: Resources,
    pub(crate) plan: &'a AuthoritativeMissionPlan,
    pub(crate) departure: i64,
}

/// Launch what has been taken from its stocks. Returns the fleet and its arrival.
pub(crate) async fn launch_delivery(
    transaction: &Transaction<'_>,
    delivery: &NewDelivery<'_>,
) -> Result<(i32, i64), FleetWriteError> {
    // Not guessable: a player could otherwise use the id for a launch of their
    // own and so block the delivery.
    let mut nonce = [0_u8; 16];
    OsRng.fill_bytes(&mut nonce);
    let command_id = format!(
        "{}:{:032x}",
        delivery.mission_type.as_str(),
        u128::from_be_bytes(nonce)
    );
    let fingerprint: [u8; 32] = Sha256::digest(command_id.as_bytes()).into();
    let arrival = delivery.departure + delivery.plan.travel_time_seconds;
    let (fleet_id, arrival) = store_fleet(
        transaction,
        &NewFleet {
            bashing: None,
            user_id: delivery.account.user_id,
            universe_id: delivery.account.universe_id,
            command_id: &command_id,
            fingerprint: &fingerprint,
            mission_type: delivery.mission_type,
            source: delivery.source,
            target_kind: target_kind(delivery.mission_type),
            target: delivery.target,
            target_coordinates: delivery.target_coordinates.clone(),
            acs_group_id: None,
            acs_schedule_generation: 0,
            ships: &delivery.ships.by_type(),
            cargo: &delivery.cargo,
            plan: delivery.plan,
            departure: delivery.departure,
            unadjusted_arrival: arrival,
            arrival,
            return_at: arrival + delivery.plan.travel_time_seconds,
        },
    )
    .await?;
    Ok((fleet_id, arrival))
}

/// Lock the agreement of an arriving delivery, and name the players it
/// concerns. The caller holds the fleet and locks the players next.
pub(crate) async fn lock_delivery(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    players: &mut Vec<i32>,
) -> DbResult<()> {
    if mission.status != "outbound" {
        return Ok(());
    }
    match mission.mission_type {
        FleetMissionType::Trade => marketplace::lock_trade(transaction, mission.id, players).await,
        FleetMissionType::Treasury => {
            alliance::lock_treasury_of_fleet(transaction, mission.id).await
        }
        _ => Ok(()),
    }
}

/// The arrival of a delivery, after [`lock_delivery`] and the players' locks.
pub(crate) async fn resolve_delivery(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<ArrivalDisposition> {
    match mission.mission_type {
        FleetMissionType::Trade => marketplace::trade_fleet_arrived(transaction, mission).await,
        FleetMissionType::Treasury => alliance::treasury_fleet_arrived(transaction, mission).await,
        _ => Err("mission is not a delivery".to_string()),
    }
}

/// Before an outbound fleet turns round at its owner's wish. Trade fleets cannot
/// (MKT-005); a treasury transport ends its order. The caller holds the fleet.
pub(crate) async fn settle_recalled_delivery(
    transaction: &Transaction<'_>,
    fleet_id: i32,
) -> Result<(), FleetWriteError> {
    let mission_type = transaction
        .query_one(
            "SELECT mission_type FROM fleets WHERE id = $1",
            &[&fleet_id],
        )
        .await
        .map_err(super::types::map_fleet_db_error)?
        .get::<_, String>("mission_type");
    if mission_type == FleetMissionType::Trade.as_str() {
        return Err(FleetWriteError::Invalid(
            "a trade delivery cannot be recalled".to_string(),
        ));
    }
    if mission_type == FleetMissionType::Treasury.as_str() {
        return alliance::treasury_fleet_recalled(transaction, fleet_id).await;
    }
    Ok(())
}

/// A fleet whose phase failed as often as a fleet may, and that is still in
/// flight with everything it carries. It is tried again every hour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StuckFleetRow {
    pub fleet_id: i32,
    pub universe_id: i64,
    pub user_id: i32,
    pub mission_type: String,
    pub status: String,
    pub failed_attempts: i32,
    pub due_at_unix: i64,
    pub next_attempt_at_unix: Option<i64>,
    pub cargo_metal: i64,
    pub cargo_crystal: i64,
    pub cargo_deuterium: i64,
    pub ships: BTreeMap<String, i64>,
    pub market_listing_id: Option<i64>,
    /// Set for a treasury transport. `treasury_reserve` is what the treasury
    /// holds back for it: metal, crystal and deuterium. That is only for a
    /// withdrawal not loaded yet; a deposit is in the cargo.
    pub treasury_alliance_id: Option<i32>,
    pub treasury_reserve: [i64; 3],
}

/// A fleet that failed and is tried again, or that is overdue for any other
/// reason, and is not given up yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelayedFleetRow {
    pub fleet_id: i32,
    pub universe_id: i64,
    pub user_id: i32,
    pub mission_type: String,
    pub status: String,
    pub failed_attempts: i32,
    pub due_at_unix: i64,
    pub next_attempt_at_unix: Option<i64>,
    /// The kind of cause: of the last failure, `universe_held` while the universe
    /// is closed, or `overdue` if no attempt was counted as failed. The whole
    /// text is in the log of the scheduler.
    pub reason: String,
}

impl Database {
    /// For staff: fleets that a fault holds back, and all that are overdue by more
    /// than a minute, the longest overdue first. An attempt that ends in a
    /// deadlock counts as no failure, so failures alone do not tell.
    /// `None` for all universes.
    pub async fn delayed_fleets(&self, universe_id: Option<i64>) -> DbResult<Vec<DelayedFleetRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                "SELECT fleet.id, fleet.universe_id, fleet.user_id, fleet.mission_type,
                        fleet.status, fleet.failed_attempts,
                        EXTRACT(EPOCH FROM fleet.phase_due_at)::BIGINT AS due_at,
                        EXTRACT(EPOCH FROM fleet.retry_at)::BIGINT AS next_attempt_at,
                        CASE WHEN fleet.failed_attempts > 0
                                  THEN COALESCE(failure.reason, 'unknown')
                             WHEN universe_is_held(fleet.universe_id) THEN 'universe_held'
                             ELSE 'overdue' END AS reason
                 FROM fleets AS fleet
                 LEFT JOIN LATERAL (
                    SELECT payload->>'reasonCode' AS reason FROM fleet_mission_events
                    WHERE fleet_id = fleet.id AND event_type = 'resolution_failed'
                    ORDER BY sequence DESC LIMIT 1
                 ) AS failure ON TRUE
                 WHERE fleet.status IN ('outbound', 'holding', 'returning')
                   AND fleet.failed_attempts < $1
                   AND (fleet.failed_attempts > 0
                        OR fleet.phase_due_at < clock_timestamp() - INTERVAL '1 minute')
                   AND ($2::BIGINT IS NULL OR fleet.universe_id = $2)
                 ORDER BY fleet.phase_due_at, fleet.id",
                &[&MAX_FLEET_ATTEMPTS, &universe_id],
            )
            .await
            .map_err(db_error_text)?;
        Ok(rows
            .iter()
            .map(|row| DelayedFleetRow {
                fleet_id: row.get("id"),
                universe_id: row.get("universe_id"),
                user_id: row.get("user_id"),
                mission_type: row.get("mission_type"),
                status: row.get("status"),
                failed_attempts: row.get("failed_attempts"),
                due_at_unix: row.get("due_at"),
                next_attempt_at_unix: row.get("next_attempt_at"),
                reason: row.get("reason"),
            })
            .collect())
    }

    /// For staff: every stuck fleet, of all missions, the longest overdue first.
    /// `None` for all universes.
    pub async fn stuck_fleets(&self, universe_id: Option<i64>) -> DbResult<Vec<StuckFleetRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                "SELECT fleet.id, fleet.universe_id, fleet.user_id, fleet.mission_type,
                        fleet.status, fleet.failed_attempts,
                        EXTRACT(EPOCH FROM fleet.phase_due_at)::BIGINT AS due_at,
                        EXTRACT(EPOCH FROM fleet.retry_at)::BIGINT AS next_attempt_at,
                        fleet.cargo_metal, fleet.cargo_crystal, fleet.cargo_deuterium,
                        (SELECT COALESCE(jsonb_object_agg(ship_type, current_count), '{}')
                         FROM fleet_mission_ships WHERE fleet_id = fleet.id) AS ships,
                        listing.id AS listing_id, treasury.alliance_id,
                        COALESCE(reserve.metal, 0) AS reserve_metal,
                        COALESCE(reserve.crystal, 0) AS reserve_crystal,
                        COALESCE(reserve.deuterium, 0) AS reserve_deuterium
                 FROM fleets AS fleet
                 LEFT JOIN market_listings AS listing
                   ON listing.goods_fleet_id = fleet.id OR listing.payment_fleet_id = fleet.id
                 LEFT JOIN alliance_treasury_deliveries AS treasury
                   ON treasury.fleet_id = fleet.id
                 LEFT JOIN alliance_treasury_deliveries AS reserve
                   ON reserve.id = treasury.id AND reserve.status = 'under_way'
                  AND reserve.direction = 'withdrawal'
                 WHERE fleet.status IN ('outbound', 'holding', 'returning')
                   AND fleet.failed_attempts >= $1
                   AND ($2::BIGINT IS NULL OR fleet.universe_id = $2)
                 ORDER BY fleet.phase_due_at, fleet.id",
                &[&MAX_FLEET_ATTEMPTS, &universe_id],
            )
            .await
            .map_err(db_error_text)?;
        rows.iter()
            .map(|row| {
                Ok(StuckFleetRow {
                    fleet_id: row.get("id"),
                    universe_id: row.get("universe_id"),
                    user_id: row.get("user_id"),
                    mission_type: row.get("mission_type"),
                    status: row.get("status"),
                    failed_attempts: row.get("failed_attempts"),
                    due_at_unix: row.get("due_at"),
                    next_attempt_at_unix: row.get("next_attempt_at"),
                    cargo_metal: row.get("cargo_metal"),
                    cargo_crystal: row.get("cargo_crystal"),
                    cargo_deuterium: row.get("cargo_deuterium"),
                    ships: serde_json::from_value(row.get("ships"))
                        .map_err(|error| error.to_string())?,
                    market_listing_id: row.get("listing_id"),
                    treasury_alliance_id: row.get("alliance_id"),
                    treasury_reserve: [
                        row.get("reserve_metal"),
                        row.get("reserve_crystal"),
                        row.get("reserve_deuterium"),
                    ],
                })
            })
            .collect()
    }
}
