//! Espionage arrivals: ESP-001 to ESP-006.

use std::collections::BTreeMap;

use game_economy::{Building, Location, Technology};
use game_espionage::{counter_espionage_chance, report_detail_level, ReportDetail};
use game_fleet::FleetTargetKind;
use tokio_postgres::types::Json;
use tokio_postgres::Transaction;

use super::arrival::lock_resolution_target;
use super::notices::{notify_player, Notice, NoticeSubject};
use super::types::{
    db_error_text, derive_phase_seed, location_table_and_id, mission_origin_json,
    mission_target_json, ArrivalDisposition, ClaimedMission, LocationState,
};
use crate::DbResult;

const PROBE: &str = "espionage_probe";

pub(crate) async fn resolve_espionage(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<ArrivalDisposition> {
    let target = lock_resolution_target(transaction, mission).await?;
    let probes = mission.ships.get(PROBE).copied().unwrap_or(0);
    let probe_count = u32::try_from(probes).unwrap_or(u32::MAX);
    let spy_level = espionage_level(transaction, mission.user_id).await?;
    let target_level = espionage_level(transaction, target.owner_id).await?;
    let chance = counter_espionage_chance(spy_level, target_level, probe_count);

    notify_player(
        transaction,
        Notice {
            user_id: target.owner_id,
            kind: "espionage_detected",
            title: "Foreign espionage detected",
            message: "Another player's espionage probes were near your position.",
            priority: 3,
            subject: NoticeSubject::Fleet(mission.id),
            metadata: serde_json::json!({
                "event": "espionage_detected",
                "origin": mission_origin_json(mission),
                "target": mission_target_json(mission),
                "counterEspionageChance": chance
            }),
        },
    )
    .await
    .map_err(|error| error.to_string())?;

    // ESP-003: one roll for the whole flight; if it hits, every probe is lost.
    if phase_roll(mission) < chance {
        transaction
            .execute(
                "UPDATE fleet_mission_ships SET current_count = 0
                 WHERE fleet_id = $1 AND ship_type = $2",
                &[&mission.id, &PROBE],
            )
            .await
            .map_err(db_error_text)?;
        notify_player(
            transaction,
            Notice {
                user_id: mission.user_id,
                kind: "espionage_report",
                title: "Espionage probes lost",
                message: "Your probes were destroyed before they could report.",
                priority: 3,
                subject: NoticeSubject::Fleet(mission.id),
                metadata: serde_json::json!({
                    "event": "espionage_probes_lost",
                    "target": mission_target_json(mission),
                    "probesLost": probes
                }),
            },
        )
        .await
        .map_err(|error| error.to_string())?;
        let result = serde_json::json!({
            "mission": "espionage", "outcome": "probes_lost", "probesLost": probes
        });
        let escort_left = mission
            .ships
            .iter()
            .any(|(ship_type, count)| ship_type != PROBE && *count > 0);
        return Ok(if escort_left {
            ArrivalDisposition::Returning(result)
        } else {
            ArrivalDisposition::Destroyed(result)
        });
    }

    let detail = report_detail_level(spy_level, target_level, probe_count);
    let report_id = store_report(transaction, mission, &target, detail, probes, chance).await?;
    notify_player(
        transaction,
        Notice {
            user_id: mission.user_id,
            kind: "espionage_report",
            title: "Espionage report",
            message: "Your probes have sent a report.",
            priority: 2,
            subject: NoticeSubject::EspionageReport(report_id),
            metadata: serde_json::json!({
                "event": "espionage_report",
                "espionageReportId": report_id,
                "target": mission_target_json(mission)
            }),
        },
    )
    .await
    .map_err(|error| error.to_string())?;
    Ok(ArrivalDisposition::Returning(serde_json::json!({
        "mission": "espionage", "outcome": "report", "espionageReportId": report_id
    })))
}

/// Store only what the detail level reveals; the rest stays NULL.
async fn store_report(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    target: &LocationState,
    detail: ReportDetail,
    probes: i64,
    chance: f64,
) -> DbResult<i32> {
    let ships = if detail >= ReportDetail::Fleet {
        let mut ships = target.ships.clone();
        ships.extend(location_levels(transaction, target, &["solar_satellite"]).await?);
        Some(ships)
    } else {
        None
    };
    let defenses = (detail >= ReportDetail::Defense).then_some(&target.defenses);
    let buildings = if detail >= ReportDetail::Buildings {
        let location = match mission.target_kind {
            FleetTargetKind::Moon => Location::Moon,
            _ => Location::Planet,
        };
        let columns = Building::ALL
            .iter()
            .filter_map(|building| building.column(location))
            .collect::<Vec<_>>();
        Some(location_levels(transaction, target, &columns).await?)
    } else {
        None
    };
    let research = if detail >= ReportDetail::Research {
        let columns = Technology::ALL
            .iter()
            .map(|technology| technology.column())
            .collect::<Vec<_>>();
        Some(
            read_counts(
                transaction,
                "research",
                "user_id",
                target.owner_id,
                &columns,
            )
            .await?,
        )
    } else {
        None
    };
    let detail_level = match detail {
        ReportDetail::Resources => "resources",
        ReportDetail::Fleet => "fleet",
        ReportDetail::Defense => "defense",
        ReportDetail::Buildings => "buildings",
        ReportDetail::Research => "research",
    };
    transaction
        .query_one(
            "INSERT INTO espionage_reports
                (universe_id, fleet_id, spy_id, target_owner_id, target_kind,
                 target_galaxy, target_system, target_position, detail_level,
                 probes_sent, counter_espionage_chance,
                 resources, ships, defenses, buildings, research)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)
             RETURNING id",
            &[
                &mission.universe_id,
                &mission.id,
                &mission.user_id,
                &target.owner_id,
                &mission.target_kind.as_str(),
                &mission.target_galaxy,
                &mission.target_system,
                &mission.target_position,
                &detail_level,
                &probes,
                &chance,
                &Json(serde_json::json!({
                    "metal": target.metal,
                    "crystal": target.crystal,
                    "deuterium": target.deuterium
                })),
                &ships.map(Json),
                &defenses.map(Json),
                &buildings.map(Json),
                &research.map(Json),
            ],
        )
        .await
        .map(|row| row.get("id"))
        .map_err(db_error_text)
}

async fn espionage_level(transaction: &Transaction<'_>, user_id: i32) -> DbResult<u32> {
    let levels = read_counts(
        transaction,
        "research",
        "user_id",
        user_id,
        &["espionage_technology"],
    )
    .await?;
    let level = levels.get("espionage_technology").copied().unwrap_or(0);
    Ok(u32::try_from(level.max(0)).unwrap_or(u32::MAX))
}

async fn location_levels(
    transaction: &Transaction<'_>,
    target: &LocationState,
    columns: &[&str],
) -> DbResult<BTreeMap<String, i64>> {
    let (table, id) = location_table_and_id(target).map_err(|error| error.to_string())?;
    read_counts(transaction, table, "id", id, columns).await
}

/// Whole-number columns of one row. Names come from the rules tables, never
/// from a request. A player without a research row has no research.
async fn read_counts(
    transaction: &Transaction<'_>,
    table: &str,
    key: &str,
    id: i32,
    columns: &[&str],
) -> DbResult<BTreeMap<String, i64>> {
    let selected = columns
        .iter()
        .map(|column| format!("COALESCE({column}, 0)::BIGINT AS {column}"))
        .collect::<Vec<_>>()
        .join(", ");
    let row = transaction
        .query_opt(
            &format!("SELECT {selected} FROM {table} WHERE {key} = $1"),
            &[&id],
        )
        .await
        .map_err(db_error_text)?;
    Ok(columns
        .iter()
        .map(|column| {
            let count = row.as_ref().map_or(0, |row| row.get::<_, i64>(*column));
            (column.to_string(), count)
        })
        .collect())
}

/// Uniform in 0..1, the same for every attempt at this arrival.
fn phase_roll(mission: &ClaimedMission) -> f64 {
    let seed = derive_phase_seed(mission, b"espionage");
    let mut bytes = [0_u8; 8];
    bytes.copy_from_slice(&seed[..8]);
    (u64::from_le_bytes(bytes) >> 11) as f64 / (1_u64 << 53) as f64
}
