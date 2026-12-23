//! Missile attacks (SHP-008): launch, impact and reports.
//!
//! A row of `missile_attacks` is first the flight and then the report. Missiles
//! do not come back, use no fleet slot and need no fuel. They destroy defences
//! on a planet and nothing else; nothing they destroy is rebuilt.

mod impact;
mod launch;
mod rules;

use std::collections::BTreeMap;

use tokio_postgres::{Row, Transaction};

use crate::fleet::map_fleet_db_error;
use crate::{
    notify, older_than, Database, DbResult, FleetWriteError, NotificationInput, NotifyError,
};

pub use impact::MissileProcessResult;

const MAX_PAGE: i64 = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissileLaunchInput {
    pub user_id: String,
    pub universe_id: i64,
    pub command_id: String,
    pub origin_planet_id: String,
    pub target_galaxy: i32,
    pub target_system: i32,
    pub target_position: i32,
    pub missiles: i64,
    /// Defence that is hit first.
    pub primary_target: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissileLaunchResult {
    pub attack: MissileAttackRow,
    pub idempotent_replay: bool,
}

/// What a launch would do, from the calculation the launch itself uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissilePreview {
    /// Server time the arrival is counted from.
    pub now_unix: i64,
    pub arrives_at_unix: i64,
    pub duration_seconds: i64,
    pub distance_systems: i64,
    pub range_systems: i64,
    pub missiles_available: i64,
}

/// An attack as its attacker sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissileAttackRow {
    pub id: i32,
    pub command_id: String,
    pub status: String,
    pub origin: (i32, i32, i32),
    pub target: (i32, i32, i32),
    pub missiles: i64,
    pub primary_target: Option<String>,
    pub launched_at_unix: i64,
    pub arrives_at_unix: i64,
}

/// The report of an impact, as its reader may see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissileReportRow {
    pub id: i32,
    /// `attacker` or `defender`: the side of the reader.
    pub role: String,
    pub outcome: String,
    pub opponent: String,
    pub origin: (i32, i32, i32),
    pub target: (i32, i32, i32),
    pub missiles: i64,
    pub intercepted: i64,
    pub destroyed: BTreeMap<String, i64>,
    /// Only for the attacker who chose it.
    pub primary_target: Option<String>,
    pub resolved_at_unix: i64,
}

/// Neither side learns the technology of the other, nor the attacker what is
/// left on the planet. The defender hears only of missiles that arrived: a
/// flight that ended otherwise is no report for them.
const REPORT_SELECT: &str = "SELECT attack.id, attack.outcome, attack.missiles,
        attack.intercepted, attack.destroyed,
        attack.origin_galaxy, attack.origin_system, attack.origin_position,
        attack.target_galaxy, attack.target_system, attack.target_position,
        CASE WHEN attack.attacker_id = $2 THEN 'attacker' ELSE 'defender' END AS role,
        CASE WHEN attack.attacker_id = $2 THEN defender.username
             ELSE attacker.username END AS opponent,
        CASE WHEN attack.attacker_id = $2 THEN attack.primary_target END AS primary_target,
        EXTRACT(EPOCH FROM attack.resolved_at)::BIGINT AS resolved_at_unix
    FROM missile_attacks AS attack
    JOIN users AS attacker ON attacker.id = attack.attacker_id
    JOIN users AS defender ON defender.id = attack.defender_id
    WHERE attack.universe_id = $1 AND (attack.attacker_id = $2 OR attack.defender_id = $2)
      AND $2 IN (SELECT missile_report_readers(attack))";

impl Database {
    /// The player's own missiles in flight, the next impact first.
    pub async fn missiles_in_flight(
        &self,
        user_id: &str,
        universe_id: i64,
    ) -> DbResult<Vec<MissileAttackRow>> {
        let Ok(user_id) = user_id.parse::<i32>() else {
            return Ok(Vec::new());
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query(
                "SELECT *, unix_seconds(launched_at) AS launched_at_unix,
                        unix_seconds(arrives_at) AS arrives_at_unix
                 FROM missile_attacks
                 WHERE universe_id = $1 AND attacker_id = $2 AND status = 'in_flight'
                 ORDER BY arrives_at, id",
                &[&universe_id, &user_id],
            )
            .await
            .map(|rows| rows.iter().map(map_attack).collect())
            .map_err(|error| error.to_string())
    }

    /// Impacts the player was part of, newest first. `before` continues after
    /// the last id of the previous page.
    pub async fn missile_reports_for_user(
        &self,
        user_id: &str,
        universe_id: i64,
        before: Option<i32>,
        limit: i64,
    ) -> DbResult<Vec<MissileReportRow>> {
        let Ok(user_id) = user_id.parse::<i32>() else {
            return Ok(Vec::new());
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query(
                &format!(
                    "{REPORT_SELECT} AND {}
                     ORDER BY attack.resolved_at DESC, attack.id DESC LIMIT $4",
                    older_than("missile_attacks", "attack.", "resolved_at", "$3::INTEGER")
                ),
                &[&universe_id, &user_id, &before, &limit.clamp(1, MAX_PAGE)],
            )
            .await
            .map_err(|error| error.to_string())?
            .iter()
            .map(map_report)
            .collect()
    }

    /// One report. Someone else's is the same as one that does not exist.
    pub async fn missile_report_for_user(
        &self,
        user_id: &str,
        universe_id: i64,
        report_id: &str,
    ) -> DbResult<Option<MissileReportRow>> {
        let (Ok(user_id), Ok(report_id)) = (user_id.parse::<i32>(), report_id.parse::<i32>())
        else {
            return Ok(None);
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query_opt(
                &format!("{REPORT_SELECT} AND attack.id = $3"),
                &[&universe_id, &user_id, &report_id],
            )
            .await
            .map_err(|error| error.to_string())?
            .as_ref()
            .map(map_report)
            .transpose()
    }
}

fn place(row: &Row, prefix: &str) -> (i32, i32, i32) {
    let part = |name: &str| row.get::<_, i32>(format!("{prefix}_{name}").as_str());
    (part("galaxy"), part("system"), part("position"))
}

fn map_attack(row: &Row) -> MissileAttackRow {
    MissileAttackRow {
        id: row.get("id"),
        command_id: row.get("command_id"),
        status: row.get("status"),
        origin: place(row, "origin"),
        target: place(row, "target"),
        missiles: row.get("missiles"),
        primary_target: row.get("primary_target"),
        launched_at_unix: row.get("launched_at_unix"),
        arrives_at_unix: row.get("arrives_at_unix"),
    }
}

fn map_report(row: &Row) -> DbResult<MissileReportRow> {
    Ok(MissileReportRow {
        id: row.get("id"),
        role: row.get("role"),
        outcome: row.get("outcome"),
        opponent: row.get("opponent"),
        origin: place(row, "origin"),
        target: place(row, "target"),
        missiles: row.get("missiles"),
        intercepted: row.get("intercepted"),
        destroyed: serde_json::from_value(row.get("destroyed"))
            .map_err(|error| format!("stored missile report is unreadable: {error}"))?,
        primary_target: row.get("primary_target"),
        resolved_at_unix: row.get("resolved_at_unix"),
    })
}

struct MissileNotice<'a> {
    user_id: i32,
    attack_id: i32,
    kind: &'a str,
    priority: i32,
    title: &'a str,
    message: &'a str,
    /// The receiver can read all of it.
    metadata: serde_json::Value,
}

/// A notification the player has switched off is not an error.
async fn tell_player(
    transaction: &Transaction<'_>,
    notice: MissileNotice<'_>,
) -> Result<(), FleetWriteError> {
    notify(
        transaction,
        &NotificationInput {
            priority: Some(notice.priority),
            reference: Some(("missile_attack", notice.attack_id)),
            metadata: Some(notice.metadata),
            ..NotificationInput::new(notice.user_id, notice.kind, notice.title, notice.message)
        },
    )
    .await
    .map(|_| ())
    .map_err(|error| match error {
        NotifyError::Database(error) => map_fleet_db_error(error),
        other => FleetWriteError::Database(other.to_string()),
    })
}
