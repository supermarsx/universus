//! The sensor phalanx (section 5 of the moon mechanics).

use game_fleet::FleetTargetKind;
use game_moon::mechanics::{phalanx_covers, phalanx_sees, scan_wait_seconds, LegEnd};
use rand::Rng;

use super::{db_error, last_use, MoonActionError};
use crate::config::load_balance_for_user;
use crate::{lock_site, Database, DbResult, Site};

/// Scans the owner can look back at (MOO-027).
const LISTED_SCANS: i64 = 20;
/// Shown times are off by up to this much (MOO-024).
pub const PHALANX_TIME_ERROR_SECONDS: i64 = 1;

/// One flight between two planets. The phalanx tells neither whose it is nor
/// which ships and cargo it has (MOO-023).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhalanxMovement {
    pub mission_type: String,
    /// On the way back to its origin.
    pub returning: bool,
    pub origin: (i32, i32, i32),
    pub destination: (i32, i32, i32),
    /// Unix seconds; `None` once the fleet has been there or was recalled.
    pub arrives_at: Option<i64>,
    /// `None` if the fleet stays at its destination.
    pub returns_at: Option<i64>,
    pub fleet_speed: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhalanxScan {
    pub target: (i32, i32, i32),
    pub movements: Vec<PhalanxMovement>,
    pub deuterium_cost: i64,
    pub deuterium_left: i64,
    pub next_scan_in_seconds: i64,
}

/// A line of the owner's scan log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhalanxScanRecord {
    pub target: (i32, i32, i32),
    pub movements: i32,
    pub deuterium_cost: i64,
    pub scanned_at: i64,
}

impl Database {
    /// Scan a planet from a moon of the player. Deuterium and cooldown are
    /// taken only if the scan succeeds.
    pub async fn phalanx_scan(
        &self,
        user_id: &str,
        moon_id: i32,
        target: (i32, i32, i32),
    ) -> Result<PhalanxScan, MoonActionError> {
        let user_id = user_id
            .parse::<i32>()
            .map_err(|_| MoonActionError::NotFound)?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| MoonActionError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(db_error)?;
        // The moon stays locked, so two scans cannot share one cooldown.
        let moon = lock_site(
            &transaction,
            user_id,
            Site::Moon(moon_id),
            Some("sensor_phalanx"),
        )
        .await?;
        if moon.on_vacation {
            return Err(conflict("The phalanx does not work in vacation mode"));
        }
        let level = moon.current_level.unwrap_or(0);
        if level < 1 {
            return Err(conflict("This moon has no sensor phalanx"));
        }
        let settings = load_balance_for_user(&*transaction, user_id)
            .await
            .map_err(|error| MoonActionError::Database(error.to_string()))?;
        let state = transaction
            .query_one(
                "SELECT moon.universe_id, planet.galaxy, planet.system,
                        FLOOR(EXTRACT(EPOCH FROM
                            clock_timestamp() AT TIME ZONE 'UTC' - moon.last_scan_time))::BIGINT
                          AS scan_age,
                        (SELECT COUNT(*) FROM phalanx_scans AS scan
                         WHERE scan.moon_id = moon.id
                           AND scan.scanned_at >= date_trunc('day', clock_timestamp(), 'UTC'))
                          AS scans_today,
                        CEIL(EXTRACT(EPOCH FROM
                            date_trunc('day', clock_timestamp(), 'UTC') + INTERVAL '1 day'
                            - clock_timestamp()))::BIGINT AS day_ends_in
                 FROM moons AS moon
                 JOIN planets AS planet ON planet.id = moon.planet_id
                 WHERE moon.id = $1",
                &[&moon_id],
            )
            .await
            .map_err(db_error)?;
        let here = (state.get("galaxy"), state.get("system"));
        if !phalanx_covers(level, here, (target.0, target.1)) {
            return Err(MoonActionError::Invalid(
                "The target is out of range".to_string(),
            ));
        }
        let planet = transaction
            .query_opt(
                "SELECT planet.id, owner.vacation_mode
                 FROM planets AS planet
                 JOIN users AS owner ON owner.id = planet.user_id
                 WHERE planet.universe_id = $1 AND planet.galaxy = $2
                   AND planet.system = $3 AND planet.position = $4",
                &[
                    &state.get::<_, i64>("universe_id"),
                    &target.0,
                    &target.1,
                    &target.2,
                ],
            )
            .await
            .map_err(db_error)?
            .ok_or_else(|| {
                MoonActionError::Invalid("There is no planet at these coordinates".to_string())
            })?;
        if planet.get("vacation_mode") {
            return Err(conflict(
                "The owner of this planet is in vacation mode, so it cannot be scanned",
            ));
        }
        let seconds = scan_wait_seconds(last_use(state.get("scan_age")), 0, &settings.moon);
        if seconds > 0 {
            return Err(MoonActionError::Waiting {
                reason: "The phalanx is recharging".to_string(),
                seconds,
            });
        }
        let limit = settings.moon_limits.daily_scans;
        if limit > 0 && state.get::<_, i64>("scans_today") >= limit {
            return Err(MoonActionError::Waiting {
                reason: format!("This phalanx can make {limit} scans a day"),
                seconds: state.get::<_, i64>("day_ends_in").max(1),
            });
        }
        let cost = settings.moon.scan_cost_deuterium;
        if moon.deuterium < cost {
            return Err(MoonActionError::Invalid(format!(
                "A scan costs {cost} deuterium. The moon has {}",
                moon.deuterium
            )));
        }

        let movements = visible_movements(&transaction, planet.get("id")).await?;
        transaction
            .execute(
                "UPDATE moons
                 SET deuterium = deuterium - $2,
                     last_scan_time = clock_timestamp() AT TIME ZONE 'UTC'
                 WHERE id = $1",
                &[&moon_id, &cost],
            )
            .await
            .map_err(db_error)?;
        transaction
            .execute(
                "INSERT INTO phalanx_scans
                    (moon_id, user_id, target_galaxy, target_system, target_position,
                     movements, deuterium_cost)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
                &[
                    &moon_id,
                    &user_id,
                    &target.0,
                    &target.1,
                    &target.2,
                    &i32::try_from(movements.len()).unwrap_or(i32::MAX),
                    &cost,
                ],
            )
            .await
            .map_err(db_error)?;
        transaction.commit().await.map_err(db_error)?;
        Ok(PhalanxScan {
            target,
            movements,
            deuterium_cost: cost,
            deuterium_left: moon.deuterium - cost,
            next_scan_in_seconds: settings.moon.scan_cooldown_seconds,
        })
    }

    /// The last scans of one of the player's moons, newest first. `None` if the
    /// player has no such moon.
    pub async fn phalanx_scans(
        &self,
        user_id: &str,
        moon_id: i32,
    ) -> DbResult<Option<Vec<PhalanxScanRecord>>> {
        if self.moon_for_user(user_id, moon_id).await?.is_none() {
            return Ok(None);
        }
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                "SELECT target_galaxy, target_system, target_position, movements,
                        deuterium_cost,
                        FLOOR(EXTRACT(EPOCH FROM scanned_at))::BIGINT AS scanned_at
                 FROM phalanx_scans WHERE moon_id = $1
                 ORDER BY phalanx_scans.scanned_at DESC, id DESC LIMIT $2",
                &[&moon_id, &LISTED_SCANS],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(Some(
            rows.iter()
                .map(|row| PhalanxScanRecord {
                    target: (
                        row.get("target_galaxy"),
                        row.get("target_system"),
                        row.get("target_position"),
                    ),
                    movements: row.get("movements"),
                    deuterium_cost: row.get("deuterium_cost"),
                    scanned_at: row.get("scanned_at"),
                })
                .collect(),
        ))
    }
}

/// Flights to or from the planet whose both ends are planets (MOO-022),
/// whatever their mission.
async fn visible_movements(
    transaction: &tokio_postgres::Transaction<'_>,
    planet_id: i32,
) -> Result<Vec<PhalanxMovement>, MoonActionError> {
    let rows = transaction
        .query(
            "SELECT mission_type, status, origin_kind, target_kind,
                    origin_galaxy, origin_system, origin_position,
                    target_galaxy, target_system, target_position,
                    fleet_speed::BIGINT AS fleet_speed,
                    EXTRACT(EPOCH FROM arrives_at)::BIGINT AS arrives_at,
                    EXTRACT(EPOCH FROM returns_at)::BIGINT AS returns_at
             FROM fleets
             WHERE status IN ('outbound', 'holding', 'returning')
               AND (origin_planet_id = $1 OR target_planet_id = $1)
             ORDER BY phase_due_at, id",
            &[&planet_id],
        )
        .await
        .map_err(db_error)?;
    let mut random = rand::thread_rng();
    let mut blurred = |time: i64| {
        time + random.gen_range(-PHALANX_TIME_ERROR_SECONDS..=PHALANX_TIME_ERROR_SECONDS)
    };
    Ok(rows
        .iter()
        .filter(|row| {
            phalanx_sees(
                leg_end(row.get("origin_kind")),
                leg_end(row.get("target_kind")),
            )
        })
        .map(|row| {
            let mission_type = row.get::<_, String>("mission_type");
            let returning = row.get::<_, &str>("status") == "returning";
            let stays = mission_type == "deploy" && !returning;
            PhalanxMovement {
                origin: (
                    row.get("origin_galaxy"),
                    row.get("origin_system"),
                    row.get("origin_position"),
                ),
                destination: (
                    row.get("target_galaxy"),
                    row.get("target_system"),
                    row.get("target_position"),
                ),
                arrives_at: (!returning)
                    .then(|| row.get::<_, Option<i64>>("arrives_at"))
                    .flatten()
                    .map(&mut blurred),
                returns_at: (!stays)
                    .then(|| row.get::<_, Option<i64>>("returns_at"))
                    .flatten()
                    .map(&mut blurred),
                fleet_speed: row.get("fleet_speed"),
                returning,
                mission_type,
            }
        })
        .collect())
}

fn leg_end(kind: &str) -> LegEnd {
    match kind.parse::<FleetTargetKind>() {
        Ok(FleetTargetKind::Planet) => LegEnd::Planet,
        Ok(FleetTargetKind::Moon) => LegEnd::Moon,
        _ => LegEnd::Other,
    }
}

fn conflict(message: &str) -> MoonActionError {
    MoonActionError::Conflict(message.to_string())
}
