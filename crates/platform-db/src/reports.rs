//! Combat and espionage reports, as their readers may see them.
//!
//! Every query is bound to the reader. A report that belongs to someone else is
//! the same as one that does not exist. Who may read a battle is decided by the
//! database function `combat_reports_readable_by`, for the inbox as well. Two things stay in the database: the
//! battle seed (CMB-013), and the counter-espionage chance of a spy report,
//! from which the spy could work out the target's espionage level.

use crate::{Database, DbResult};

const MAX_REPORT_PAGE: i64 = 100;

/// One side of a battle. Fields are `None` for battles fought before the
/// server recorded them.
#[derive(Debug, Clone, PartialEq)]
pub struct CombatReportSide {
    pub user_id: Option<i32>,
    pub username: Option<String>,
    pub technology: Option<serde_json::Value>,
    pub forces: Option<serde_json::Value>,
    pub losses: serde_json::Value,
}

/// One fleet of a battle, or the garrison (CMB-017).
#[derive(Debug, Clone, PartialEq)]
pub struct CombatReportParticipant {
    /// `attacker` or `defender`.
    pub side: String,
    /// Place in the forces per round of that side.
    pub slot: i32,
    /// `None` for an erased account.
    pub user_id: Option<i32>,
    pub username: Option<String>,
    pub technology: serde_json::Value,
    pub forces: serde_json::Value,
    pub losses: serde_json::Value,
    pub rebuilt: serde_json::Value,
    /// Metal, crystal and deuterium that the reader's own fleet took. `None` for
    /// others, and where one attacker took all the loot of the report.
    pub own_loot: Option<[i64; 3]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CombatReportRow {
    pub summary: CombatReportSummaryRow,
    pub attacker: CombatReportSide,
    pub defender: CombatReportSide,
    /// Everyone who fought, the leader and the garrison first on their side. Empty
    /// for battles fought before the server recorded them.
    pub participants: Vec<CombatReportParticipant>,
    pub rounds: serde_json::Value,
    pub defense_rebuilt: Option<serde_json::Value>,
    /// The roll for a new moon. `None` if there was none.
    pub moon_creation: Option<serde_json::Value>,
    pub moon_destruction: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CombatReportSummaryRow {
    pub id: i32,
    /// `attacker` or `defender`: the side of the reader.
    pub role: String,
    pub winner: String,
    pub opponent: Option<String>,
    pub fought_at_unix: i64,
    pub target_kind: Option<String>,
    pub galaxy: i32,
    pub system: i32,
    pub position: i32,
    pub loot_metal: i64,
    pub loot_crystal: i64,
    pub loot_deuterium: i64,
    pub debris_metal: i64,
    pub debris_crystal: i64,
}

/// A category that the probes did not reveal is `None`, never zero.
#[derive(Debug, Clone, PartialEq)]
pub struct EspionageReportRow {
    pub id: i32,
    pub created_at_unix: i64,
    pub target_username: String,
    pub target_kind: String,
    pub galaxy: i32,
    pub system: i32,
    pub position: i32,
    pub detail_level: String,
    pub probes_sent: i64,
    pub resources: serde_json::Value,
    pub ships: Option<serde_json::Value>,
    pub defenses: Option<serde_json::Value>,
    pub buildings: Option<serde_json::Value>,
    pub research: Option<serde_json::Value>,
}

const COMBAT_SUMMARY: &str = "report.id, report.winner,
    reader.side AS role,
    CASE WHEN reader.side = 'attacker' THEN defender.username
         ELSE attacker.username END AS opponent,
    EXTRACT(EPOCH FROM report.fought_at)::BIGINT AS fought_at_unix,
    report.target_kind, report.planet_galaxy, report.planet_system, report.planet_position,
    COALESCE(report.loot_metal, 0) AS loot_metal,
    COALESCE(report.loot_crystal, 0) AS loot_crystal,
    COALESCE(report.loot_deuterium, 0) AS loot_deuterium,
    COALESCE(report.debris_metal, 0) AS debris_metal,
    COALESCE(report.debris_crystal, 0) AS debris_crystal";

const COMBAT_SOURCE: &str = "FROM combat_reports AS report
    CROSS JOIN LATERAL (SELECT combat_report_side(report.id, $2) AS side) AS reader
    LEFT JOIN users AS attacker
        ON attacker.id = report.attacker_id AND attacker.privacy_erased_at IS NULL
    LEFT JOIN users AS defender
        ON defender.id = report.defender_id AND defender.privacy_erased_at IS NULL
    WHERE report.universe_id = $1 AND report.id IN (SELECT combat_reports_readable_by($2))";

const ESPIONAGE_SELECT: &str = "SELECT report.id, target.username, report.target_kind,
        EXTRACT(EPOCH FROM report.created_at)::BIGINT AS created_at_unix,
        report.target_galaxy, report.target_system, report.target_position,
        report.detail_level, report.probes_sent,
        report.resources, report.ships, report.defenses, report.buildings, report.research
    FROM espionage_reports AS report
    JOIN users AS target ON target.id = report.target_owner_id
    WHERE report.universe_id = $1 AND report.spy_id = $2";

impl Database {
    /// Battles the player took part in, newest first. `before` continues after
    /// the last id of the previous page.
    pub async fn combat_reports_for_user(
        &self,
        user_id: &str,
        universe_id: i64,
        before: Option<i32>,
        limit: i64,
    ) -> DbResult<Vec<CombatReportSummaryRow>> {
        let Ok(user_id) = user_id.parse::<i32>() else {
            return Ok(Vec::new());
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query(
                &format!(
                    "SELECT {COMBAT_SUMMARY} {COMBAT_SOURCE}
                       AND ($3::INTEGER IS NULL OR report.id < $3)
                     ORDER BY report.id DESC LIMIT $4"
                ),
                &[
                    &universe_id,
                    &user_id,
                    &before,
                    &limit.clamp(1, MAX_REPORT_PAGE),
                ],
            )
            .await
            .map(|rows| rows.iter().map(map_combat_summary).collect())
            .map_err(|error| error.to_string())
    }

    /// One battle, if the player took part in it.
    pub async fn combat_report_for_user(
        &self,
        user_id: &str,
        universe_id: i64,
        report_id: &str,
    ) -> DbResult<Option<CombatReportRow>> {
        let (Ok(user_id), Ok(report_id)) = (user_id.parse::<i32>(), report_id.parse::<i32>())
        else {
            return Ok(None);
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_opt(
                &format!(
                    "SELECT {COMBAT_SUMMARY},
                            attacker.id AS attacker_id, attacker.username AS attacker_name,
                            defender.id AS defender_id, defender.username AS defender_name,
                            report.attacker_technology, report.defender_technology,
                            report.attacker_forces, report.defender_forces,
                            report.attacker_losses, report.defender_losses,
                            report.rounds, report.defense_rebuilt,
                            report.moon_creation, report.moon_destruction
                     {COMBAT_SOURCE} AND report.id = $3"
                ),
                &[&universe_id, &user_id, &report_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        let Some(row) = row else {
            return Ok(None);
        };
        let participants = client
            .query(
                "SELECT part.side, part.slot, player.id AS user_id, player.username,
                        part.technology, part.forces, part.losses, part.rebuilt,
                        part.user_id = $2 AND part.side = 'attacker'
                            AND EXISTS (SELECT 1 FROM combat_report_participants AS other
                                        WHERE other.report_id = part.report_id
                                          AND other.side = 'attacker'
                                          AND other.slot <> part.slot) AS shares_loot,
                        part.loot_metal, part.loot_crystal, part.loot_deuterium
                 FROM combat_report_participants AS part
                 LEFT JOIN users AS player
                     ON player.id = part.user_id AND player.privacy_erased_at IS NULL
                 WHERE part.report_id = $1 ORDER BY part.side, part.slot",
                &[&report_id, &user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(Some(CombatReportRow {
            summary: map_combat_summary(&row),
            attacker: CombatReportSide {
                user_id: row.get("attacker_id"),
                username: row.get("attacker_name"),
                technology: row.get("attacker_technology"),
                forces: row.get("attacker_forces"),
                losses: row.get("attacker_losses"),
            },
            defender: CombatReportSide {
                user_id: row.get("defender_id"),
                username: row.get("defender_name"),
                technology: row.get("defender_technology"),
                forces: row.get("defender_forces"),
                losses: row.get("defender_losses"),
            },
            participants: participants.iter().map(map_participant).collect(),
            rounds: row.get("rounds"),
            defense_rebuilt: row.get("defense_rebuilt"),
            moon_creation: row.get("moon_creation"),
            moon_destruction: row.get("moon_destruction"),
        }))
    }

    /// Reports the player's own probes sent back, newest first.
    pub async fn espionage_reports_for_user(
        &self,
        user_id: &str,
        universe_id: i64,
        before: Option<i32>,
        limit: i64,
    ) -> DbResult<Vec<EspionageReportRow>> {
        let Ok(user_id) = user_id.parse::<i32>() else {
            return Ok(Vec::new());
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query(
                &format!(
                    "{ESPIONAGE_SELECT} AND ($3::INTEGER IS NULL OR report.id < $3)
                     ORDER BY report.id DESC LIMIT $4"
                ),
                &[
                    &universe_id,
                    &user_id,
                    &before,
                    &limit.clamp(1, MAX_REPORT_PAGE),
                ],
            )
            .await
            .map(|rows| rows.iter().map(map_espionage_report).collect())
            .map_err(|error| error.to_string())
    }

    /// One espionage report, only for the spy.
    pub async fn espionage_report_for_user(
        &self,
        user_id: &str,
        universe_id: i64,
        report_id: &str,
    ) -> DbResult<Option<EspionageReportRow>> {
        let (Ok(user_id), Ok(report_id)) = (user_id.parse::<i32>(), report_id.parse::<i32>())
        else {
            return Ok(None);
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query_opt(
                &format!("{ESPIONAGE_SELECT} AND report.id = $3"),
                &[&universe_id, &user_id, &report_id],
            )
            .await
            .map(|row| row.as_ref().map(map_espionage_report))
            .map_err(|error| error.to_string())
    }
}

fn map_combat_summary(row: &tokio_postgres::Row) -> CombatReportSummaryRow {
    CombatReportSummaryRow {
        id: row.get("id"),
        role: row.get("role"),
        winner: row.get("winner"),
        opponent: row.get("opponent"),
        fought_at_unix: row.get("fought_at_unix"),
        target_kind: row.get("target_kind"),
        galaxy: row.get("planet_galaxy"),
        system: row.get("planet_system"),
        position: row.get("planet_position"),
        loot_metal: row.get("loot_metal"),
        loot_crystal: row.get("loot_crystal"),
        loot_deuterium: row.get("loot_deuterium"),
        debris_metal: row.get("debris_metal"),
        debris_crystal: row.get("debris_crystal"),
    }
}

fn map_participant(row: &tokio_postgres::Row) -> CombatReportParticipant {
    CombatReportParticipant {
        side: row.get("side"),
        slot: row.get("slot"),
        user_id: row.get("user_id"),
        username: row.get("username"),
        technology: row.get("technology"),
        forces: row.get("forces"),
        losses: row.get("losses"),
        rebuilt: row.get("rebuilt"),
        own_loot: row.get::<_, bool>("shares_loot").then(|| {
            [
                row.get("loot_metal"),
                row.get("loot_crystal"),
                row.get("loot_deuterium"),
            ]
        }),
    }
}

fn map_espionage_report(row: &tokio_postgres::Row) -> EspionageReportRow {
    EspionageReportRow {
        id: row.get("id"),
        created_at_unix: row.get("created_at_unix"),
        target_username: row.get("username"),
        target_kind: row.get("target_kind"),
        galaxy: row.get("target_galaxy"),
        system: row.get("target_system"),
        position: row.get("target_position"),
        detail_level: row.get("detail_level"),
        probes_sent: row.get("probes_sent"),
        resources: row.get("resources"),
        ships: row.get("ships"),
        defenses: row.get("defenses"),
        buildings: row.get("buildings"),
        research: row.get("research"),
    }
}
