//! Launch of interplanetary missiles: checks, stock and idempotency.

use game_economy::tech::{Building, Requirement};
use game_economy::{Unit, UnitClass};
use game_fleet::{Coordinates, FleetMissionType};
use sha2::{Digest, Sha256};
use tokio_postgres::types::Json;
use tokio_postgres::Row;

use crate::cached::{Cached, Transaction};
use crate::config::load_balance_for;

use super::rules::{flight_seconds, range_in_systems};
use super::{
    map_attack, tell_player, MissileAttackRow, MissileLaunchInput, MissileLaunchResult,
    MissileNotice, MissilePreview,
};
use crate::bots::ensure_bot_limits;
use crate::fleet::{
    admit_attack, fingerprint_field, lock_players, map_fleet_db_error, parse_i32,
    player_is_elsewhere, position_json,
};
use crate::{Database, FleetWriteError};

const MAX_COMMAND_ID_BYTES: usize = 128;

/// A launch that has passed every check. Nothing has been taken yet.
struct PreparedLaunch {
    origin: Coordinates,
    defender_id: i32,
    target_planet_id: i32,
    available: i64,
    systems: i64,
    range: i64,
    duration_seconds: i64,
}

/// An order in its stored form.
struct Order {
    user_id: i32,
    origin_planet_id: i32,
    target: Coordinates,
    primary_target: Option<Unit>,
}

impl Database {
    /// What a launch would do now, or why it would be refused. Nothing is
    /// changed, and the command id is not used.
    pub async fn preview_missiles(
        &self,
        input: MissileLaunchInput,
    ) -> Result<MissilePreview, FleetWriteError> {
        let order = read_order(&input)?;
        self.settle_launch_planet(&input).await?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| FleetWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_fleet_db_error)?;
        lock_both_players(&transaction, &input, &order).await?;
        let launch = prepare(&transaction, &input, &order).await?;
        let times = transaction
            .query_one("SELECT unix_seconds(statement_timestamp()), unix_seconds(play_deadline(play_hours,
                        statement_timestamp(), statement_timestamp()+$2::bigint*interval '1 second'))
                        FROM universes WHERE id=$1", &[&input.universe_id,&launch.duration_seconds])
            .await
            .map_err(map_fleet_db_error)?;
        transaction.rollback().await.map_err(map_fleet_db_error)?;
        Ok(MissilePreview {
            now_unix: times.get(0),
            arrives_at_unix: times.get(1),
            duration_seconds: launch.duration_seconds,
            distance_systems: launch.systems,
            range_systems: launch.range,
            missiles_available: launch.available,
        })
    }

    /// Take the missiles from the silo and send them. The same command id gives
    /// the first launch again.
    pub async fn launch_missiles(
        &self,
        input: MissileLaunchInput,
    ) -> Result<MissileLaunchResult, FleetWriteError> {
        let order = read_order(&input)?;
        if input.command_id.is_empty() || input.command_id.len() > MAX_COMMAND_ID_BYTES {
            return Err(FleetWriteError::Invalid(
                "command id is outside supported bounds".to_string(),
            ));
        }
        self.settle_launch_planet(&input).await?;
        let fingerprint = fingerprint(&input, &order);
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| FleetWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_fleet_db_error)?;
        lock_both_players(&transaction, &input, &order).await?;
        if let Some(attack) =
            find_replay(&transaction, order.user_id, &input.command_id, &fingerprint).await?
        {
            return Ok(MissileLaunchResult {
                attack,
                idempotent_replay: true,
            });
        }
        let launch = prepare(&transaction, &input, &order).await?;
        let taken = transaction
            .execute(
                "UPDATE planets SET interplanetary_missile = interplanetary_missile - $2
                 WHERE id = $1 AND interplanetary_missile >= $2",
                &[&order.origin_planet_id, &input.missiles],
            )
            .await
            .map_err(map_fleet_db_error)?;
        if taken != 1 {
            return Err(FleetWriteError::Retryable(
                "the silo changed during the launch".to_string(),
            ));
        }
        let row = transaction
            .query_one(
                "INSERT INTO missile_attacks
                    (universe_id, attacker_id, defender_id, command_id, request_fingerprint,
                     origin_planet_id, origin_galaxy, origin_system, origin_position,
                     target_planet_id, target_galaxy, target_system, target_position,
                     missiles, primary_target, duration_seconds, launched_at, arrives_at)
                 SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16,
                        moment.now, moment.now + $16::BIGINT * INTERVAL '1 second'
                 FROM (SELECT clock_timestamp() AS now) AS moment
                 RETURNING *, unix_seconds(launched_at) AS launched_at_unix,
                              unix_seconds(arrives_at) AS arrives_at_unix",
                &[
                    &input.universe_id,
                    &order.user_id,
                    &launch.defender_id,
                    &input.command_id,
                    &&fingerprint[..],
                    &order.origin_planet_id,
                    &launch.origin.galaxy,
                    &launch.origin.system,
                    &launch.origin.position,
                    &launch.target_planet_id,
                    &order.target.galaxy,
                    &order.target.system,
                    &order.target.position,
                    &input.missiles,
                    &order.primary_target.map(Unit::key),
                    &launch.duration_seconds,
                ],
            )
            .await
            .map_err(map_fleet_db_error)?;
        let attack = map_attack(&row);
        record_launch(&transaction, &order, &launch, &attack).await?;
        transaction.commit().await.map_err(map_fleet_db_error)?;
        Ok(MissileLaunchResult {
            attack,
            idempotent_replay: false,
        })
    }

    /// Missiles whose building time is over belong to the stock (SHP-007).
    async fn settle_launch_planet(
        &self,
        input: &MissileLaunchInput,
    ) -> Result<(), FleetWriteError> {
        self.gameplay_planet_for_user(&input.user_id, &input.origin_planet_id)
            .await
            .map_err(FleetWriteError::Database)?
            .map(|_| ())
            .ok_or(FleetWriteError::NotFound)
    }
}

fn read_order(input: &MissileLaunchInput) -> Result<Order, FleetWriteError> {
    if input.missiles <= 0 {
        return Err(FleetWriteError::Invalid(
            "at least one missile must be launched".to_string(),
        ));
    }
    let primary_target = input
        .primary_target
        .as_deref()
        .map(|name| {
            Unit::parse(name)
                .ok()
                .filter(|unit| unit.class() == UnitClass::Defence)
                .ok_or_else(|| {
                    FleetWriteError::Invalid("the primary target must be a defence".to_string())
                })
        })
        .transpose()?;
    Ok(Order {
        user_id: parse_i32(&input.user_id)?,
        origin_planet_id: parse_i32(&input.origin_planet_id)?,
        target: Coordinates::new(
            input.target_galaxy,
            input.target_system,
            input.target_position,
        ),
        primary_target,
    })
}

/// As at the launch of a fleet: players first, in the order of their ids, then
/// the starting planet, then the target. The admission checks the owner again.
async fn lock_both_players(
    transaction: &Transaction<'_>,
    input: &MissileLaunchInput,
    order: &Order,
) -> Result<(), FleetWriteError> {
    let mut players = vec![order.user_id];
    players.extend(
        transaction
            .query_opt(
                "SELECT user_id FROM planets
                 WHERE universe_id = $1 AND galaxy = $2 AND system = $3 AND position = $4",
                &[
                    &input.universe_id,
                    &order.target.galaxy,
                    &order.target.system,
                    &order.target.position,
                ],
            )
            .await
            .map_err(map_fleet_db_error)?
            .map(|row| row.get::<_, i32>("user_id")),
    );
    lock_players(transaction, &players).await
}

async fn prepare(
    transaction: &Transaction<'_>,
    input: &MissileLaunchInput,
    order: &Order,
) -> Result<PreparedLaunch, FleetWriteError> {
    let invalid = |message: String| Err(FleetWriteError::Invalid(message));
    let silo = transaction
        .query_opt(
            "SELECT galaxy, system, position, interplanetary_missile,
                    COALESCE(missile_silo, 0) AS silo_level
             FROM planets
             WHERE id = $1 AND user_id = $2 AND universe_id = $3
             FOR UPDATE",
            &[&order.origin_planet_id, &order.user_id, &input.universe_id],
        )
        .await
        .map_err(map_fleet_db_error)?;
    let Some(silo) = silo else {
        return Err(player_is_elsewhere(transaction, order.user_id, input.universe_id).await);
    };
    let origin = Coordinates::new(silo.get("galaxy"), silo.get("system"), silo.get("position"));
    let admitted =
        admit_attack(transaction, order.user_id, input.universe_id, &order.target).await?;
    ensure_bot_limits(
        transaction,
        order.user_id,
        admitted.target.owner_id,
        FleetMissionType::Attack,
    )
    .await?;

    let needed = silo_level_needed();
    if silo.get::<_, i32>("silo_level") < needed {
        return invalid(format!("a missile silo of level {needed} is needed"));
    }
    let available = silo.get::<_, i64>("interplanetary_missile");
    if available < input.missiles {
        return invalid(format!(
            "the silo holds {available} interplanetary missiles"
        ));
    }
    if origin.galaxy != order.target.galaxy {
        return invalid("missiles cannot leave their galaxy".to_string());
    }
    let settings = load_balance_for(&**transaction, Some(input.universe_id))
        .await
        .map_err(|error| FleetWriteError::Database(error.to_string()))?
        .missiles;
    let systems = i64::from(origin.system.abs_diff(order.target.system));
    let Some(range) = range_in_systems(admitted.impulse_drive, &settings) else {
        return invalid("the impulse drive is not developed enough for missiles".to_string());
    };
    if systems > range {
        return invalid(format!(
            "the target is {systems} systems away, but missiles reach only {range}"
        ));
    }
    Ok(PreparedLaunch {
        origin,
        defender_id: admitted.target.owner_id,
        target_planet_id: admitted.target.planet_id,
        available,
        systems,
        range,
        duration_seconds: flight_seconds(systems, &settings, &admitted.config.movement(100, 0)),
    })
}

/// The silo level without which the missile cannot be built.
fn silo_level_needed() -> i32 {
    Unit::InterplanetaryMissile
        .spec()
        .requirements
        .iter()
        .find_map(|requirement| match requirement {
            Requirement::Building(Building::MissileSilo, level) => Some(*level),
            _ => None,
        })
        .unwrap_or(1)
}

async fn find_replay(
    transaction: &Transaction<'_>,
    user_id: i32,
    command_id: &str,
    fingerprint: &[u8; 32],
) -> Result<Option<MissileAttackRow>, FleetWriteError> {
    let row: Option<Row> = transaction
        .query_opt(
            "SELECT *, unix_seconds(launched_at) AS launched_at_unix,
                    unix_seconds(arrives_at) AS arrives_at_unix
             FROM missile_attacks WHERE attacker_id = $1 AND command_id = $2",
            &[&user_id, &command_id],
        )
        .await
        .map_err(map_fleet_db_error)?;
    match row {
        Some(row) if row.get::<_, &[u8]>("request_fingerprint") != &fingerprint[..] => {
            Err(FleetWriteError::IdempotencyConflict)
        }
        row => Ok(row.as_ref().map(map_attack)),
    }
}

fn fingerprint(input: &MissileLaunchInput, order: &Order) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"universus-missile-launch-v1\0");
    for field in [
        &input.universe_id.to_be_bytes()[..],
        &order.origin_planet_id.to_be_bytes(),
        &order.target.galaxy.to_be_bytes(),
        &order.target.system.to_be_bytes(),
        &order.target.position.to_be_bytes(),
        &input.missiles.to_be_bytes(),
        order.primary_target.map_or("", Unit::key).as_bytes(),
    ] {
        fingerprint_field(&mut hasher, field);
    }
    hasher.finalize().into()
}

/// The activity log, and the warning for the target (FLT-021): origin, target
/// and time of arrival, but not how many missiles come.
async fn record_launch(
    transaction: &Transaction<'_>,
    order: &Order,
    launch: &PreparedLaunch,
    attack: &MissileAttackRow,
) -> Result<(), FleetWriteError> {
    transaction
        .execute(
            "INSERT INTO player_activity_log (user_id, activity_type, activity_data, planet_id)
             VALUES ($1, 'fleet_dispatch', $2, $3)",
            &[
                &order.user_id,
                &Json(serde_json::json!({
                    "missileAttackId": attack.id,
                    "missionType": "missile_attack",
                    "commandId": attack.command_id
                })),
                &order.origin_planet_id,
            ],
        )
        .await
        .map_err(map_fleet_db_error)?;
    tell_player(
        transaction,
        MissileNotice {
            user_id: launch.defender_id,
            attack_id: attack.id,
            kind: "under_attack",
            priority: 5,
            metadata: serde_json::json!({
                "event": "incoming_missiles",
                "origin": position_json("planet", &launch.origin),
                "target": position_json("planet", &order.target),
                "arrivesAt": attack.arrives_at_unix
            }),
        },
    )
    .await
}
