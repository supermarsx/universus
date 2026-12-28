//! Combat and espionage reports. Someone else's report answers 404, like one
//! that does not exist, unless somebody who fought shows it to the alliance.

use axum::extract::{Path, Query};
use axum::response::Response;
use axum::routing::{delete, get, put};
use axum::{Extension, Router};
use platform_db::{
    CombatReportParticipant, CombatReportRow, CombatReportSide, CombatReportSummaryRow, Database,
    EspionageReportRow, ReportSharing, ShareOutcome,
};
use serde::Deserialize;

use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, conflict, not_found, service_unavailable, success};

const DEFAULT_PAGE: i64 = 25;

#[derive(Debug, Deserialize)]
struct PageQuery {
    /// Id of the last report of the previous page.
    before: Option<i32>,
    limit: Option<i64>,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/reports/combat", ActorPolicy::Player),
    rule!("GET", "/api/reports/combat/shared", ActorPolicy::Player),
    rule!("GET", "/api/reports/combat/:report_id", ActorPolicy::Player),
    rule!(
        "PUT",
        "/api/reports/combat/:report_id/share",
        ActorPolicy::Player
    ),
    rule!(
        "DELETE",
        "/api/reports/combat/:report_id/share",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/reports/espionage", ActorPolicy::Player),
    rule!(
        "GET",
        "/api/reports/espionage/:report_id",
        ActorPolicy::Player
    ),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/reports/combat", get(list_combat_handler))
        .route("/api/reports/combat/shared", get(list_shared_handler))
        .route("/api/reports/combat/:report_id", get(get_combat_handler))
        .route("/api/reports/combat/:report_id/share", put(share_handler))
        .route(
            "/api/reports/combat/:report_id/share",
            delete(stop_sharing_handler),
        )
        .route("/api/reports/espionage", get(list_espionage_handler))
        .route(
            "/api/reports/espionage/:report_id",
            get(get_espionage_handler),
        )
}

async fn list_combat_handler(
    AuthUser(user): AuthUser,
    Query(page): Query<PageQuery>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    match database
        .combat_reports_for_user(
            &user.user_id,
            universe_id,
            page.before,
            page.limit.unwrap_or(DEFAULT_PAGE),
        )
        .await
    {
        Ok(reports) => success(reports.iter().map(combat_summary).collect::<Vec<_>>()),
        Err(error) => failed(&error),
    }
}

async fn get_combat_handler(
    AuthUser(user): AuthUser,
    Path(report_id): Path<String>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    match database
        .combat_report_for_user(&user.user_id, universe_id, &report_id)
        .await
    {
        Ok(Some(report)) => success(combat_payload(&report)),
        Ok(None) => not_found("Report not found"),
        Err(error) => failed(&error),
    }
}

/// What members show to the alliance of the player (CMB-018).
async fn list_shared_handler(
    AuthUser(user): AuthUser,
    Query(page): Query<PageQuery>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    match database
        .shared_combat_reports_for_user(
            &user.user_id,
            universe_id,
            page.before,
            page.limit.unwrap_or(DEFAULT_PAGE),
        )
        .await
    {
        Ok(reports) => success(
            reports
                .iter()
                .map(|report| {
                    let mut payload = combat_summary(&report.summary);
                    payload["sharedBy"] = report.shared_by.as_str().into();
                    payload
                })
                .collect::<Vec<_>>(),
        ),
        Err(error) => failed(&error),
    }
}

async fn share_handler(
    AuthUser(user): AuthUser,
    Path(report_id): Path<String>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let (Ok(user_id), Ok(report_id)) = (user.user_id.parse(), report_id.parse()) else {
        return not_found("Report not found");
    };
    match database.share_combat_report(user_id, report_id).await {
        Ok(ShareOutcome::Done) => success(serde_json::json!({ "shared": true })),
        Ok(ShareOutcome::NotFound) => not_found("Report not found"),
        Ok(ShareOutcome::NoAlliance) => conflict("You are not in an alliance"),
        Err(error) => failed(&error),
    }
}

async fn stop_sharing_handler(
    AuthUser(user): AuthUser,
    Path(report_id): Path<String>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let (Ok(user_id), Ok(report_id)) = (user.user_id.parse(), report_id.parse()) else {
        return not_found("Report not found");
    };
    match database
        .stop_sharing_combat_report(user_id, report_id)
        .await
    {
        Ok(()) => success(serde_json::json!({ "shared": false })),
        Err(error) => failed(&error),
    }
}

async fn list_espionage_handler(
    AuthUser(user): AuthUser,
    Query(page): Query<PageQuery>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    match database
        .espionage_reports_for_user(
            &user.user_id,
            universe_id,
            page.before,
            page.limit.unwrap_or(DEFAULT_PAGE),
        )
        .await
    {
        Ok(reports) => success(reports.iter().map(espionage_payload).collect::<Vec<_>>()),
        Err(error) => failed(&error),
    }
}

async fn get_espionage_handler(
    AuthUser(user): AuthUser,
    Path(report_id): Path<String>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    match database
        .visible_spy_report(&user.user_id, universe_id, &report_id)
        .await
    {
        Ok(Some((report, alliance, mine, shared))) => {
            let mut payload = espionage_payload(&report);
            if let Some(alliance_id) = alliance {
                payload["allianceShare"] =
                    serde_json::json!({"allianceId":alliance_id,"mine":mine,"shared":shared});
            }
            success(payload)
        }
        Ok(None) => not_found("Report not found"),
        Err(error) => failed(&error),
    }
}

fn combat_summary(report: &CombatReportSummaryRow) -> serde_json::Value {
    serde_json::json!({
        "reportId": report.id,
        "role": report.role,
        "winner": report.winner,
        "opponent": report.opponent,
        "foughtAt": report.fought_at_unix,
        "target": {
            "kind": report.target_kind,
            "galaxy": report.galaxy,
            "system": report.system,
            "position": report.position
        },
        "loot": {
            "metal": report.loot_metal,
            "crystal": report.loot_crystal,
            "deuterium": report.loot_deuterium
        },
        "debris": {"metal": report.debris_metal, "crystal": report.debris_crystal}
    })
}

fn combat_payload(report: &CombatReportRow) -> serde_json::Value {
    let mut payload = combat_summary(&report.summary);
    payload["attacker"] = side_payload(&report.attacker);
    payload["defender"] = side_payload(&report.defender);
    payload["participants"] = report
        .participants
        .iter()
        .map(participant_payload)
        .collect();
    payload["rounds"] = report.rounds.clone();
    payload["defensesRebuilt"] = serde_json::json!(report.defense_rebuilt);
    payload["moonCreation"] = serde_json::json!(report.moon_creation);
    payload["moonDestruction"] = serde_json::json!(report.moon_destruction);
    match &report.sharing {
        ReportSharing::By(member) => payload["sharedBy"] = member.as_str().into(),
        ReportSharing::Own {
            in_alliance,
            shared,
        } => {
            payload["sharing"] = serde_json::json!({ "inAlliance": in_alliance, "shared": shared })
        }
    }
    payload
}

/// What the report shows of everyone (CMB-017). In a joint attack the reader's own
/// row has the share of the loot.
fn participant_payload(part: &CombatReportParticipant) -> serde_json::Value {
    let mut payload = serde_json::json!({
        "side": part.side,
        "slot": part.slot,
        "playerId": part.user_id,
        "username": part.username,
        "technology": part.technology,
        "forces": part.forces,
        "losses": part.losses,
        "rebuilt": part.rebuilt
    });
    if let Some([metal, crystal, deuterium]) = part.own_loot {
        payload["ownLoot"] =
            serde_json::json!({"metal": metal, "crystal": crystal, "deuterium": deuterium});
    }
    payload
}

fn side_payload(side: &CombatReportSide) -> serde_json::Value {
    serde_json::json!({
        "playerId": side.user_id,
        "username": side.username,
        "technology": side.technology,
        "forces": side.forces,
        "losses": side.losses
    })
}

/// `null` means "not revealed". `unknown` names those categories, so that no
/// client has to guess.
fn espionage_payload(report: &EspionageReportRow) -> serde_json::Value {
    let unknown = [
        ("ships", report.ships.is_none()),
        ("defenses", report.defenses.is_none()),
        ("buildings", report.buildings.is_none()),
        ("research", report.research.is_none()),
    ]
    .into_iter()
    .filter_map(|(category, hidden)| hidden.then_some(category))
    .collect::<Vec<_>>();
    serde_json::json!({
        "reportId": report.id,
        "createdAt": report.created_at_unix,
        "target": {
            "username": report.target_username,
            "kind": report.target_kind,
            "galaxy": report.galaxy,
            "system": report.system,
            "position": report.position
        },
        "detailLevel": report.detail_level,
        "probesSent": report.probes_sent,
        "resources": report.resources,
        "ships": report.ships,
        "defenses": report.defenses,
        "buildings": report.buildings,
        "research": report.research,
        "unknown": unknown
    })
}

fn failed(error: &str) -> Response {
    tracing::error!(%error, "report query failed");
    unavailable()
}

fn unavailable() -> Response {
    service_unavailable("Reports are unavailable")
}

fn universe_required() -> Response {
    bad_request("Reports require a universe-scoped session")
}
