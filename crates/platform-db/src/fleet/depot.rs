//! Alliance depot: deuterium from a planet for ships of allies that hold there
//! (ACS-011). It pays for a longer stay. The owner of the planet gives the
//! order, which is the consent.

use game_acs::{depot_allowance, holding_fuel, MAX_HOLD_SECONDS};
use game_economy::Unit;
use game_fleet::movement::{ship_movement, DriveLevels};
use tokio_postgres::GenericClient;

use crate::cached::{Cached, Transaction};

use super::acs::ensure_verified;
use super::config::load_fleet_server_config;
use super::launch::{lock_account, lock_players};
use super::notices::{append_fleet_event, notify_player, Notice, NoticeSubject};
use super::types::{map_fleet_db_error, parse_i32, FleetWriteError};
use crate::gameplay::settle::lock_planet;
use crate::{Database, FleetSettings, GameplayWriteError};

/// A stay shorter than this is not worth an order (FLT-011).
const MIN_EXTENSION_SECONDS: i64 = 60;

/// A fleet of another player that holds at the planet or its moon. Its ships
/// are not shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepotGuest {
    pub fleet_id: i32,
    pub username: Option<String>,
    pub at_moon: bool,
    pub holds_until_unix: i64,
    /// How much longer it could stay (ACS-008).
    pub longest_extension_seconds: i64,
    /// What an hour more costs.
    pub deuterium_per_hour: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepotView {
    pub planet_id: i32,
    pub level: i32,
    /// What the depot can still hand out now.
    pub available: i64,
    pub guests: Vec<DepotGuest>,
}

#[derive(Debug, Clone)]
pub struct DepotSupplyInput {
    pub user_id: String,
    pub universe_id: i64,
    pub command_id: String,
    pub planet_id: String,
    pub fleet_id: String,
    pub hold_seconds: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepotSupplyResult {
    pub deuterium: i64,
    pub hold_seconds: i64,
    pub holds_until_unix: i64,
    pub idempotent_replay: bool,
}

impl Database {
    /// `None` if the planet is not the player's.
    pub async fn alliance_depot(
        &self,
        user_id: &str,
        universe_id: i64,
        planet_id: &str,
    ) -> Result<Option<DepotView>, FleetWriteError> {
        let user_id = parse_i32(user_id)?;
        let Ok(planet_id) = parse_i32(planet_id) else {
            return Ok(None);
        };
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| FleetWriteError::Database(error.to_string()))?;
        let Some(planet) = client
            .query_opt(
                "SELECT COALESCE(alliance_depot, 0) AS level FROM planets
                 WHERE id = $1 AND user_id = $2 AND universe_id = $3",
                &[&planet_id, &user_id, &universe_id],
            )
            .await
            .map_err(map_fleet_db_error)?
        else {
            return Ok(None);
        };
        let settings = crate::config::load_balance_for(&**client, Some(universe_id))
            .await
            .map_err(|error| FleetWriteError::Database(error.to_string()))?
            .fleet;
        let level = planet.get("level");
        let enabled = settings.acs_enabled
            && settings.acs_defend_enabled
            && settings.depot_deuterium_per_hour > 0;
        let given = given_in_last_hour(&**client, planet_id).await?;
        let rows = client
            .query(
                "SELECT fleet.id, fleet.user_id, fleet.target_kind = 'moon' AS at_moon,
                        CASE WHEN player.privacy_erased_at IS NULL THEN player.username END AS name,
                        unix_seconds(fleet.phase_due_at) AS holds_until,
                        extract(epoch FROM play_elapsed(fleet.universe_id,fleet.arrives_at,fleet.phase_due_at))::bigint AS active_hold
                 FROM fleets AS fleet JOIN users AS player ON player.id = fleet.user_id
                 WHERE fleet.target_planet_id = $1 AND fleet.status = 'holding'
                   AND fleet.mission_type = 'acs_defend' AND fleet.user_id <> $2
                 ORDER BY fleet.id",
                &[&planet_id, &user_id],
            )
            .await
            .map_err(map_fleet_db_error)?;
        let mut guests = Vec::with_capacity(rows.len());
        for row in &rows {
            let fleet_id = row.get("id");
            let burn =
                burn_per_ten_hours(&**client, fleet_id, row.get("user_id"), &settings).await?;
            let holds_until = row.get::<_, i64>("holds_until");
            let longest_extension_seconds = if enabled
                && settings
                    .acs_ally(&**client, user_id, row.get("user_id"))
                    .await?
            {
                (settings.acs_max_hold_seconds - row.get::<_, i64>("active_hold")).max(0)
            } else {
                0
            };
            guests.push(DepotGuest {
                fleet_id,
                username: row.get("name"),
                at_moon: row.get("at_moon"),
                holds_until_unix: holds_until,
                longest_extension_seconds,
                deuterium_per_hour: holding_fuel(burn, 3_600).ok_or_else(too_much)?,
            });
        }
        Ok(Some(DepotView {
            planet_id,
            level,
            available: if enabled {
                depot_allowance(level, settings.depot_deuterium_per_hour, given)
            } else {
                0
            },
            guests,
        }))
    }

    /// Pay for a longer stay of an ally's fleet from the stock of the planet.
    pub async fn supply_holding_fleet(
        &self,
        input: &DepotSupplyInput,
    ) -> Result<DepotSupplyResult, FleetWriteError> {
        let user_id = parse_i32(&input.user_id)?;
        let planet_id = parse_i32(&input.planet_id).map_err(|_| FleetWriteError::NotFound)?;
        let fleet_id = parse_i32(&input.fleet_id).map_err(|_| FleetWriteError::NotFound)?;
        let command_id = input.command_id.trim();
        if command_id.is_empty() || command_id.len() > 128 || command_id.contains('\0') {
            return refuse("command id is outside supported bounds");
        }
        if !(MIN_EXTENSION_SECONDS..=MAX_HOLD_SECONDS).contains(&input.hold_seconds) {
            return refuse("the stay can be extended by 1 minute to 48 hours");
        }
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| FleetWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_fleet_db_error)?;
        // The order of an arrival: fleet, players, planet.
        let fleet = transaction
            .query_opt(
                "SELECT user_id, phase_generation, target_kind, target_galaxy, target_system,
                        target_position,
                        status = 'holding' AND mission_type = 'acs_defend' AS holds,
                        unix_seconds(phase_due_at) AS holds_until,
                        extract(epoch FROM play_elapsed(universe_id,arrives_at,phase_due_at))::bigint AS active_hold,
                        unix_seconds(clock_timestamp()) AS now
                 FROM fleets
                 WHERE id = $1 AND universe_id = $2 AND target_planet_id = $3
                 FOR UPDATE",
                &[&fleet_id, &input.universe_id, &planet_id],
            )
            .await
            .map_err(map_fleet_db_error)?
            .ok_or(FleetWriteError::NotFound)?;
        let guest = fleet.get::<_, i32>("user_id");
        lock_players(&transaction, &[user_id, guest]).await?;
        lock_account(&transaction, user_id, input.universe_id).await?;
        // The host is locked, so the same order does not run twice at once.
        if let Some(earlier) = transaction
            .query_opt(
                "SELECT planet_id, fleet_id, hold_seconds, deuterium
                 FROM alliance_depot_supplies WHERE host_user_id = $1 AND command_id = $2",
                &[&user_id, &command_id],
            )
            .await
            .map_err(map_fleet_db_error)?
        {
            let same = earlier.get::<_, i32>("planet_id") == planet_id
                && earlier.get::<_, i32>("fleet_id") == fleet_id
                && earlier.get::<_, i64>("hold_seconds") == input.hold_seconds;
            if !same {
                return Err(FleetWriteError::IdempotencyConflict);
            }
            return Ok(DepotSupplyResult {
                deuterium: earlier.get("deuterium"),
                hold_seconds: input.hold_seconds,
                holds_until_unix: fleet.get("holds_until"),
                idempotent_replay: true,
            });
        }
        let planet = lock_planet(&transaction, user_id, planet_id, Some("alliance_depot"))
            .await
            .map_err(|error| match error {
                GameplayWriteError::NotFound => FleetWriteError::NotFound,
                GameplayWriteError::Retryable(message) => FleetWriteError::Retryable(message),
                other => FleetWriteError::Database(format!("{other:?}")),
            })?;
        ensure_verified(&transaction, user_id).await?;
        let holds_until = fleet.get::<_, i64>("holds_until");
        if !fleet.get::<_, bool>("holds") || holds_until <= fleet.get::<_, i64>("now") {
            return refuse("this fleet does not hold at the planet");
        }
        let rules = load_fleet_server_config(&transaction, input.universe_id)
            .await?
            .rules;
        if guest == user_id || !rules.acs_ally(&*transaction, user_id, guest).await? {
            return refuse("the depot supplies fleets of allies");
        }
        let total_hold = fleet.get::<_, i64>("active_hold") + input.hold_seconds;
        if total_hold > MAX_HOLD_SECONDS {
            return refuse("a fleet can hold for 48 hours in all");
        }
        rules.require_joint_defence(total_hold)?;
        if rules.depot_deuterium_per_hour == 0 {
            return refuse("alliance depot supply is disabled");
        }
        let burn = burn_per_ten_hours(&*transaction, fleet_id, guest, &rules).await?;
        let deuterium = holding_fuel(burn, input.hold_seconds).ok_or_else(too_much)?;
        let level = planet.current_level.unwrap_or_default();
        if level < 1 {
            return refuse("the planet has no alliance depot");
        }
        let given = given_in_last_hour(&*transaction, planet_id).await?;
        let available = depot_allowance(level, rules.depot_deuterium_per_hour, given);
        if deuterium > available {
            return refuse(&format!(
                "the depot can hand out {available} deuterium now, and this takes {deuterium}"
            ));
        }
        if planet.deuterium < deuterium {
            return Err(FleetWriteError::InsufficientResources);
        }
        let holds_until = extend_stay(&transaction, input, fleet_id, planet_id, deuterium).await?;
        transaction
            .execute(
                "INSERT INTO alliance_depot_supplies
                    (host_user_id, guest_user_id, planet_id, fleet_id, command_id, deuterium,
                     hold_seconds)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
                &[
                    &user_id,
                    &guest,
                    &planet_id,
                    &fleet_id,
                    &command_id,
                    &deuterium,
                    &input.hold_seconds,
                ],
            )
            .await
            .map_err(map_fleet_db_error)?;
        let facts = serde_json::json!({
            "holdSeconds": input.hold_seconds, "deuterium": deuterium, "holdsUntil": holds_until
        });
        append_fleet_event(
            &transaction,
            input.universe_id,
            fleet_id,
            &format!("supply:{user_id}:{command_id}"),
            "hold_extended",
            fleet.get("phase_generation"),
            None,
            facts.clone(),
        )
        .await?;
        notify_player(
            &transaction,
            Notice {
                user_id: guest,
                kind: "fleet_arrived",
                priority: 2,
                subject: NoticeSubject::Fleet(fleet_id),
                metadata: serde_json::json!({
                    "event": "hold_extended",
                    "target": {
                        "kind": fleet.get::<_, String>("target_kind"),
                        "galaxy": fleet.get::<_, i32>("target_galaxy"),
                        "system": fleet.get::<_, i32>("target_system"),
                        "position": fleet.get::<_, i32>("target_position")
                    },
                    "supply": facts
                }),
            },
        )
        .await?;
        transaction.commit().await.map_err(map_fleet_db_error)?;
        Ok(DepotSupplyResult {
            deuterium,
            hold_seconds: input.hold_seconds,
            holds_until_unix: holds_until,
            idempotent_replay: false,
        })
    }
}

/// Take the deuterium and move the end of the stay and the flight home.
async fn extend_stay(
    transaction: &Transaction<'_>,
    input: &DepotSupplyInput,
    fleet_id: i32,
    planet_id: i32,
    deuterium: i64,
) -> Result<i64, FleetWriteError> {
    let paid = transaction
        .execute(
            "UPDATE planets SET deuterium = deuterium - $2 WHERE id = $1 AND deuterium >= $2",
            &[&planet_id, &deuterium],
        )
        .await
        .map_err(map_fleet_db_error)?;
    if paid != 1 {
        return Err(FleetWriteError::InsufficientResources);
    }
    transaction
        .query_one(
            "UPDATE fleets f SET phase_due_at=later.end_hold, returns_at=later.home,
                 return_time=later.home AT TIME ZONE 'UTC'
             FROM (SELECT play_deadline(play_hours,phase_due_at,
                         phase_due_at+$2::bigint*interval '1 second') AS end_hold,
                     play_deadline(play_hours,phase_due_at,
                         phase_due_at+($2::bigint+duration_seconds)*interval '1 second') AS home
                   FROM fleets JOIN universes ON universes.id=fleets.universe_id WHERE fleets.id=$1) AS later
             WHERE f.id=$1 RETURNING unix_seconds(f.phase_due_at)",
            &[&fleet_id, &input.hold_seconds],
        )
        .await
        .map(|row| row.get(0))
        .map_err(map_fleet_db_error)
}

async fn given_in_last_hour<C>(client: &C, planet_id: i32) -> Result<i64, FleetWriteError>
where
    C: GenericClient + Sync,
{
    client
        .query_one(
            "SELECT COALESCE(SUM(deuterium), 0)::BIGINT AS given FROM alliance_depot_supplies
             WHERE planet_id = $1 AND supplied_at > clock_timestamp() - INTERVAL '1 hour'",
            &[&planet_id],
        )
        .await
        .map(|row| row.get("given"))
        .map_err(map_fleet_db_error)
}

/// FLT-011: holding costs a tenth of the flight fuel figure an hour. This is that
/// figure for the ships that are left, with the engines of their owner now.
async fn burn_per_ten_hours<C>(
    client: &C,
    fleet_id: i32,
    owner_id: i32,
    rules: &FleetSettings,
) -> Result<i128, FleetWriteError>
where
    C: GenericClient + Sync,
{
    let drives = client
        .query_opt(
            "SELECT combustion_drive, impulse_drive, hyperspace_drive FROM research
             WHERE user_id = $1",
            &[&owner_id],
        )
        .await
        .map_err(map_fleet_db_error)?
        .map_or_else(DriveLevels::default, |row| DriveLevels {
            combustion: row.get("combustion_drive"),
            impulse: row.get("impulse_drive"),
            hyperspace: row.get("hyperspace_drive"),
        });
    let ships = client
        .query(
            "SELECT ship_type, current_count FROM fleet_mission_ships WHERE fleet_id = $1",
            &[&fleet_id],
        )
        .await
        .map_err(map_fleet_db_error)?;
    let mut burn = 0_i128;
    for row in &ships {
        let unit = Unit::parse(row.get("ship_type"))
            .map_err(|error| FleetWriteError::Database(error.to_string()))?;
        let movement = ship_movement(unit, drives, rules.ship_speed_multiplier_milli)
            .map_err(|error| FleetWriteError::Database(error.0))?;
        burn += i128::from(movement.fuel) * i128::from(row.get::<_, i64>("current_count"));
    }
    // Rounded up, so that no fleet holds for free.
    Ok((burn * i128::from(rules.fuel_multiplier_milli) + 999) / 1_000)
}

fn refuse<T>(message: &str) -> Result<T, FleetWriteError> {
    Err(FleetWriteError::Invalid(message.to_string()))
}

fn too_much() -> FleetWriteError {
    FleetWriteError::Invalid("the fleet is too large to supply".to_string())
}
