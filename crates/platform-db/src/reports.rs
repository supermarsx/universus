//! Combat and espionage reports, as their readers may see them.
//!
//! Every query is bound to the reader. A report that belongs to someone else is
//! the same as one that does not exist. Who may read a battle is decided by the
//! database function `combat_reports_readable_by`, for the inbox as well. What
//! somebody who fought shows to the alliance (CMB-018) is decided by
//! `combat_reports_shared_with`. Two things stay in the database: the battle seed (CMB-013), and the counter-espionage chance of a spy report,
//! from which the spy could work out the target's espionage level.

use crate::{older_than, Database, DbResult};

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
    pub sharing: ReportSharing,
}

/// How a battle report stands to the alliance of its reader (CMB-018).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportSharing {
    /// The reader fought. `in_alliance` says whether there is one to share with.
    Own { in_alliance: bool, shared: bool },
    /// The reader sees it because this member shared it.
    By(String),
}

/// A report that a member shows to the alliance, seen from the side of that member.
#[derive(Debug, Clone, PartialEq)]
pub struct SharedReportRow {
    pub summary: CombatReportSummaryRow,
    pub shared_by: String,
}

/// What came of an order to share a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareOutcome {
    Done,
    /// It does not exist, or this player did not fight in it.
    NotFound,
    NoAlliance,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CombatReportSummaryRow {
    pub id: i32,
    /// `attacker` or `defender`: the side of the reader, or of who shared it.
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

/// Each statement says before it which reports are `seen`, and whose eyes they are
/// seen with: `viewer` is the reader, or the member who shared the report.
const COMBAT_SOURCE: &str = "FROM seen
    JOIN combat_reports AS report ON report.id = seen.report_id
    CROSS JOIN LATERAL (SELECT combat_report_side(report.id, seen.viewer) AS side) AS reader
    LEFT JOIN users AS attacker
        ON attacker.id = report.attacker_id AND attacker.privacy_erased_at IS NULL
    LEFT JOIN users AS defender
        ON defender.id = report.defender_id AND defender.privacy_erased_at IS NULL
    WHERE report.universe_id = $1";

const ESPIONAGE_SELECT: &str = "SELECT report.id, report.spy_id, report.target_owner_id, report.shared_alliance_id, target.username, report.target_kind,
        EXTRACT(EPOCH FROM report.created_at)::BIGINT AS created_at_unix,
        report.target_galaxy, report.target_system, report.target_position,
        report.detail_level, report.probes_sent,
        report.resources, report.ships, report.defenses, report.buildings, report.research
    FROM espionage_reports AS report
    JOIN users AS target ON target.id = report.target_owner_id
    WHERE report.universe_id = $1";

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
                    "WITH seen AS (
                        SELECT own.id AS report_id, $2::INTEGER AS viewer
                        FROM combat_reports_readable_by($2) AS own (id)
                     )
                     SELECT {COMBAT_SUMMARY} {COMBAT_SOURCE}
                       AND {}
                     ORDER BY report.fought_at DESC, report.id DESC LIMIT $4",
                    older_than("combat_reports", "report.", "fought_at", "$3::INTEGER")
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

    /// Battles that members show to the alliance of the player, newest first.
    pub async fn shared_combat_reports_for_user(
        &self,
        user_id: &str,
        universe_id: i64,
        before: Option<i32>,
        limit: i64,
    ) -> DbResult<Vec<SharedReportRow>> {
        let Ok(user_id) = user_id.parse::<i32>() else {
            return Ok(Vec::new());
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query(
                &format!(
                    "WITH seen AS (
                        SELECT shared.report_id, shared.shared_by AS viewer
                        FROM combat_reports_shared_with($2) AS shared
                     )
                     SELECT {COMBAT_SUMMARY},
                            (SELECT username FROM users WHERE id = seen.viewer) AS shared_by
                     {COMBAT_SOURCE}
                       AND {}
                     ORDER BY report.fought_at DESC, report.id DESC LIMIT $4",
                    older_than("combat_reports", "report.", "fought_at", "$3::INTEGER")
                ),
                &[
                    &universe_id,
                    &user_id,
                    &before,
                    &limit.clamp(1, MAX_REPORT_PAGE),
                ],
            )
            .await
            .map(|rows| {
                rows.iter()
                    .map(|row| SharedReportRow {
                        summary: map_combat_summary(row),
                        shared_by: row.get("shared_by"),
                    })
                    .collect()
            })
            .map_err(|error| error.to_string())
    }

    /// Shows a battle to the alliance the player is in now. Once more changes nothing.
    pub async fn share_combat_report(
        &self,
        user_id: i32,
        report_id: i32,
    ) -> DbResult<ShareOutcome> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            // A share from the time in another alliance moves to this one.
            .query_one(
                "WITH battle AS (
                    SELECT report.id, report.universe_id
                    FROM combat_reports_readable_by($1) AS own (id)
                    JOIN combat_reports AS report ON report.id = own.id
                    WHERE own.id = $2
                 ), added AS (
                    INSERT INTO combat_report_shares (report_id, shared_by, alliance_id, universe_id)
                    SELECT battle.id, $1, member.alliance_id, battle.universe_id
                    FROM battle JOIN alliance_members AS member ON member.user_id = $1
                    ON CONFLICT (report_id, shared_by) DO UPDATE
                        SET alliance_id = EXCLUDED.alliance_id, shared_at = now()
                        WHERE combat_report_shares.alliance_id <> EXCLUDED.alliance_id
                 )
                 SELECT EXISTS (SELECT 1 FROM battle) AS found,
                        EXISTS (SELECT 1 FROM alliance_members WHERE user_id = $1) AS in_alliance",
                &[&user_id, &report_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(if !row.get::<_, bool>("found") {
            ShareOutcome::NotFound
        } else if row.get("in_alliance") {
            ShareOutcome::Done
        } else {
            ShareOutcome::NoAlliance
        })
    }

    /// Takes back what the player shared. What others shared stays.
    pub async fn stop_sharing_combat_report(&self, user_id: i32, report_id: i32) -> DbResult<()> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute(
                "DELETE FROM combat_report_shares WHERE report_id = $1 AND shared_by = $2",
                &[&report_id, &user_id],
            )
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    /// One battle, if the player took part in it or the alliance shows it.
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
            // Who fought sees it with the own eyes, also if somebody shared it.
            .query_opt(
                &format!(
                    "WITH seen AS (
                        SELECT own.id AS report_id, $2::INTEGER AS viewer
                        FROM combat_reports_readable_by($2) AS own (id) WHERE own.id = $3
                        UNION ALL
                        SELECT shared.report_id, shared.shared_by
                        FROM combat_reports_shared_with($2) AS shared
                        WHERE shared.report_id = $3
                     )
                     SELECT {COMBAT_SUMMARY}, seen.viewer,
                            (SELECT username FROM users WHERE id = seen.viewer) AS viewer_name,
                            EXISTS (SELECT 1 FROM alliance_members WHERE user_id = $2)
                                AS in_alliance,
                            EXISTS (SELECT 1 FROM combat_report_shares AS share
                                    JOIN alliance_members AS member
                                        ON member.alliance_id = share.alliance_id
                                       AND member.user_id = share.shared_by
                                    WHERE share.report_id = report.id AND share.shared_by = $2)
                                AS shared,
                            attacker.id AS attacker_id, attacker.username AS attacker_name,
                            defender.id AS defender_id, defender.username AS defender_name,
                            report.attacker_technology, report.defender_technology,
                            report.attacker_forces, report.defender_forces,
                            report.attacker_losses, report.defender_losses,
                            report.rounds, report.defense_rebuilt,
                            report.moon_creation, report.moon_destruction
                     {COMBAT_SOURCE}
                     ORDER BY seen.viewer <> $2 LIMIT 1"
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
        let viewer: i32 = row.get("viewer");
        let shared = viewer != user_id;
        let mut report = CombatReportRow {
            sharing: if shared {
                ReportSharing::By(row.get("viewer_name"))
            } else {
                ReportSharing::Own {
                    in_alliance: row.get("in_alliance"),
                    shared: row.get("shared"),
                }
            },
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
        };
        if shared {
            report.keep_research_private(viewer);
        }
        Ok(Some(report))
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
                    "{ESPIONAGE_SELECT} AND report.spy_id = $2 AND {}
                     ORDER BY report.created_at DESC, report.id DESC LIMIT $4",
                    older_than("espionage_reports", "report.", "created_at", "$3::INTEGER")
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

    /// One detail view. A share is a reference to the original, never a copy.
    /// Both sides' current membership and account visibility are read in this statement.
    pub async fn visible_spy_report(
        &self,
        user_id: &str,
        universe: i64,
        report_id: &str,
    ) -> DbResult<Option<(EspionageReportRow, Option<i32>, bool, bool)>> {
        let (Ok(user), Ok(report)) = (user_id.parse::<i32>(), report_id.parse::<i32>()) else {
            return Ok(None);
        };
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        let row=client.query_opt(&format!(
            "WITH candidate AS ({ESPIONAGE_SELECT} AND report.id=$3)
             SELECT candidate.*, a.id AS alliance_id
             FROM candidate JOIN users viewer ON viewer.id=$2 AND viewer.universe_id=$1
             LEFT JOIN alliance_members m ON m.user_id=viewer.id
             LEFT JOIN alliances a ON a.id=m.alliance_id AND a.universe_id=$1 AND a.disbanded_at IS NULL
             WHERE candidate.spy_id=$2 OR (
               candidate.shared_alliance_id=a.id AND viewer.privacy_erased_at IS NULL
               AND NOT viewer.privacy_erasure_pending AND NOT viewer.privacy_restriction_active
               AND EXISTS (SELECT 1 FROM alliance_members source WHERE source.alliance_id=a.id AND source.user_id=candidate.spy_id)
               AND NOT EXISTS (SELECT 1 FROM users u WHERE u.id IN (candidate.spy_id,candidate.target_owner_id)
                   AND (u.privacy_erased_at IS NOT NULL OR u.privacy_erasure_pending OR u.privacy_restriction_active)))"
        ), &[&universe,&user,&report]).await.map_err(|e|e.to_string())?;
        Ok(row.map(|r| {
            let mine = r.get::<_, i32>("spy_id") == user;
            let alliance: Option<i32> = r.get("alliance_id");
            let shared = r.get::<_, Option<i32>>("shared_alliance_id").is_some();
            (map_espionage_report(&r), alliance, mine, shared)
        }))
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
                &format!("{ESPIONAGE_SELECT} AND report.spy_id = $2 AND report.id = $3"),
                &[&universe_id, &user_id, &report_id],
            )
            .await
            .map(|row| row.as_ref().map(map_espionage_report))
            .map_err(|error| error.to_string())
    }
}

impl CombatReportRow {
    /// For somebody who did not fight. The research of the others is their own
    /// matter, and only `sharer` decided to show the report. Without the strength
    /// of the shots and the shields, which give the levels away as well.
    fn keep_research_private(&mut self, sharer: i32) {
        for side in [&mut self.attacker, &mut self.defender] {
            if side.user_id != Some(sharer) {
                side.technology = None;
            }
        }
        for part in &mut self.participants {
            if part.user_id != Some(sharer) {
                part.technology = serde_json::json!({});
            }
        }
        for round in self.rounds.as_array_mut().into_iter().flatten() {
            for side in ["attackers", "defenders"] {
                if let Some(figures) = round.get_mut(side).and_then(|side| side.as_object_mut()) {
                    figures.remove("firepower");
                    figures.remove("absorbed");
                }
            }
        }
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
