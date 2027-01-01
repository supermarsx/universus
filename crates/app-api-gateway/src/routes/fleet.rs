use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_db::{
    Database, FleetLaunchInput, FleetMissionEventRow, FleetMissionRow, FleetPlace, FleetPreview,
    FleetSourceKind, FleetWriteError, IncomingAttack,
};
use serde::Deserialize;

use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::order_body::OrderBody;
use crate::response::{bad_request, conflict, not_found, service_unavailable, success, Rejection};

/// Entries on one page of past flights.
const DEFAULT_PAST_FLIGHTS: i64 = 20;
const MAX_PAST_FLIGHTS: i64 = 100;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct FleetSendRequest {
    /// Needed to send. A preview changes nothing and may leave it out.
    #[serde(default)]
    pub(super) command_id: String,
    pub(super) mission: String,
    #[serde(default = "default_source_kind")]
    pub(super) source_kind: String,
    pub(super) origin_planet_id: String,
    #[serde(default)]
    pub(super) origin_moon_id: Option<String>,
    pub(super) target_kind: String,
    pub(super) target_galaxy: i32,
    pub(super) target_system: i32,
    pub(super) target_position: i32,
    pub(super) ships: Vec<FleetSendShip>,
    #[serde(default)]
    pub(super) cargo: FleetCargoRequest,
    #[serde(default = "default_speed_percent")]
    pub(super) speed_percent: i32,
    #[serde(default)]
    pub(super) hold_seconds: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct FleetSendShip {
    ship_type: String,
    count: i64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct FleetCargoRequest {
    #[serde(default)]
    metal: i64,
    #[serde(default)]
    crystal: i64,
    #[serde(default)]
    deuterium: i64,
}

pub(super) fn default_source_kind() -> String {
    "planet".to_string()
}

pub(super) fn default_speed_percent() -> i32 {
    100
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/fleet", ActorPolicy::Player),
    rule!("GET", "/api/fleet/incoming", ActorPolicy::Player),
    rule!("GET", "/api/fleet/past", ActorPolicy::Player),
    rule!("GET", "/api/fleet/:fleet_id", ActorPolicy::Player),
    rule!("GET", "/api/fleet/:fleet_id/events", ActorPolicy::Player),
    rule!("POST", "/api/fleet/:fleet_id/recall", ActorPolicy::Player),
    rule!("POST", "/api/fleet/preview", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/fleet/expedition-calculator",
        ActorPolicy::Player
    ),
    rule!("POST", "/api/fleet/send", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/fleet", get(list_fleets_handler))
        .route("/api/fleet/incoming", get(incoming_handler))
        .route("/api/fleet/past", get(past_fleets_handler))
        .route("/api/fleet/:fleet_id", get(get_fleet_handler))
        .route("/api/fleet/:fleet_id/events", get(get_fleet_events_handler))
        .route("/api/fleet/:fleet_id/recall", post(recall_fleet_handler))
        .route("/api/fleet/preview", post(preview_fleet_handler))
        .route(
            "/api/fleet/expedition-calculator",
            post(expedition_calculator_handler),
        )
        .route("/api/fleet/send", post(send_fleet_handler))
}

/// Fleets under way. The others are at `/api/fleet/past`.
async fn list_fleets_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return bad_request("Fleet actions require a universe-scoped session");
    };
    match database
        .fleet_missions_for_user(&user.user_id, universe_id)
        .await
    {
        Ok(fleets) => {
            let now = unix_now();
            success(
                fleets
                    .into_iter()
                    .map(|fleet| {
                        // Only the owner's active missions contribute to shipyard inventory.
                        let units = serde_json::json!(fleet.ships);
                        let mut row = fleet_payload(fleet, now, false);
                        row["units"] = units;
                        row
                    })
                    .collect::<Vec<_>>(),
            )
        }
        Err(_) => repository_unavailable(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PastPage {
    before: Option<i32>,
    limit: Option<i64>,
}

/// Finished flights, the latest launch first. `nextBefore` asks for the next
/// page, and is null on the last one.
async fn past_fleets_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    page: Result<Query<PastPage>, QueryRejection>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return bad_request("Fleet actions require a universe-scoped session");
    };
    let Ok(Query(page)) = page else {
        return bad_request("before and limit must be whole numbers");
    };
    let limit = page.limit.unwrap_or(DEFAULT_PAST_FLIGHTS);
    if !(1..=MAX_PAST_FLIGHTS).contains(&limit) || page.before.is_some_and(|id| id < 1) {
        return bad_request("limit must be 1 to 100, and before the id of a fleet");
    }
    // One more than asked for tells whether there is another page.
    let mut fleets = match database
        .past_fleet_missions_for_user(&user.user_id, universe_id, page.before, limit + 1)
        .await
    {
        Ok(fleets) => fleets,
        Err(_) => return repository_unavailable(),
    };
    let more = fleets.len() as i64 > limit;
    fleets.truncate(limit as usize);
    let next = fleets.last().filter(|_| more).map(|fleet| fleet.id.clone());
    let now = unix_now();
    success(serde_json::json!({
        "fleets": fleets
            .into_iter()
            .map(|fleet| fleet_payload(fleet, now, false))
            .collect::<Vec<_>>(),
        "nextBefore": next
    }))
}

/// Hostile fleets on their way (FLT-021), without ships, cargo, mission or sender.
async fn incoming_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return bad_request("Fleet actions require a universe-scoped session");
    };
    match database
        .incoming_attacks_for_user(&user.user_id, universe_id)
        .await
    {
        Ok(attacks) => success(serde_json::json!({
            "now": unix_now(),
            "attacks": attacks.iter().map(incoming_payload).collect::<Vec<_>>()
        })),
        Err(_) => repository_unavailable(),
    }
}

fn incoming_payload(attack: &IncomingAttack) -> serde_json::Value {
    let place = |place: &FleetPlace| {
        serde_json::json!({
            "kind": place.kind,
            "galaxy": place.galaxy,
            "system": place.system,
            "position": place.position
        })
    };
    let fleets = attack
        .fleets
        .iter()
        .map(|(id, origin)| serde_json::json!({"fleetId": id.to_string(), "origin": place(origin)}))
        .collect::<Vec<_>>();
    serde_json::json!({
        "arrivesAt": attack.arrives_at_unix,
        "target": place(&attack.target),
        "ownTarget": attack.own_target,
        "fleets": fleets
    })
}

async fn get_fleet_handler(
    Path(fleet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return bad_request("Fleet actions require a universe-scoped session");
    };
    match database
        .fleet_mission_for_user(&user.user_id, universe_id, &fleet_id)
        .await
    {
        Ok(Some(fleet)) => success(fleet_payload(fleet, unix_now(), true)),
        Ok(None) => not_found("Fleet not found"),
        Err(_) => repository_unavailable(),
    }
}

async fn get_fleet_events_handler(
    Path(fleet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return bad_request("Fleet actions require a universe-scoped session");
    };
    match database
        .fleet_mission_events_for_user(&user.user_id, universe_id, &fleet_id)
        .await
    {
        Ok(events) => success(events.into_iter().map(event_payload).collect::<Vec<_>>()),
        Err(_) => repository_unavailable(),
    }
}

async fn recall_fleet_handler(
    Path(fleet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return bad_request("Fleet actions require a universe-scoped session");
    };
    match database
        .recall_fleet(&user.user_id, universe_id, &fleet_id)
        .await
    {
        Ok(fleet) => success(fleet_payload(fleet, unix_now(), true)),
        Err(error) => fleet_error_response(error),
    }
}

async fn send_fleet_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    OrderBody(input): OrderBody<FleetSendRequest>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return bad_request("Fleet actions require a universe-scoped session");
    };
    let launch = match launch_input(user.user_id, universe_id, input) {
        Ok(launch) => launch,
        Err(rejection) => return rejection.into_response(),
    };
    match database.launch_fleet(launch).await {
        Ok(result) => success(serde_json::json!({
            "accepted": true,
            "idempotentReplay": result.idempotent_replay,
            "fleet": fleet_payload(result.mission, unix_now(), true)
        })),
        Err(error) => fleet_error_response(error),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExpeditionQuestion {
    #[serde(default)]
    hold_seconds: i64,
    origin_planet_id: String,
    target_galaxy: i32,
    target_system: i32,
    ships: Vec<FleetSendShip>,
    #[serde(default = "default_speed_percent")]
    speed_percent: i32,
}

async fn expedition_calculator_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    OrderBody(question): OrderBody<ExpeditionQuestion>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return bad_request("Fleet actions require a universe-scoped session");
    };
    let input = FleetSendRequest {
        command_id: String::new(),
        mission: "expedition".into(),
        source_kind: "planet".into(),
        origin_planet_id: question.origin_planet_id,
        origin_moon_id: None,
        target_kind: "expedition_slot".into(),
        target_galaxy: question.target_galaxy,
        target_system: question.target_system,
        target_position: 0,
        ships: question.ships,
        cargo: FleetCargoRequest::default(),
        speed_percent: question.speed_percent,
        hold_seconds: question.hold_seconds,
    };
    let launch = match launch_input(user.user_id, universe_id, input) {
        Ok(launch) => launch,
        Err(rejection) => return rejection.into_response(),
    };
    match database.calculate_expedition(launch).await {
        Ok((preview, mut estimates)) => {
            if let serde_json::Value::Object(fields) = preview_payload(&preview) {
                for (key, value) in fields {
                    estimates[key] = value;
                }
            }
            success(estimates)
        }
        Err(error) => fleet_error_response(error),
    }
}

async fn preview_fleet_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    OrderBody(input): OrderBody<FleetSendRequest>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return bad_request("Fleet actions require a universe-scoped session");
    };
    let launch = match launch_input(user.user_id, universe_id, input) {
        Ok(launch) => launch,
        Err(rejection) => return rejection.into_response(),
    };
    match database.preview_fleet(launch).await {
        Ok(preview) => success(preview_payload(&preview)),
        Err(error) => fleet_error_response(error),
    }
}

pub(super) fn launch_input(
    user_id: String,
    universe_id: i64,
    input: FleetSendRequest,
) -> Result<FleetLaunchInput, Rejection> {
    let source_kind = match input.source_kind.trim().to_ascii_lowercase().as_str() {
        "planet" => FleetSourceKind::Planet,
        "moon" => FleetSourceKind::Moon,
        _ => return Err(bad_request("Source kind must be planet or moon").into()),
    };
    let mut ships = BTreeMap::new();
    for ship in input.ships {
        let Some(ship_type) = canonical_ship_type(&ship.ship_type) else {
            return Err(bad_request("Unsupported ship type").into());
        };
        if ship.count <= 0 || ships.insert(ship_type.to_string(), ship.count).is_some() {
            return Err(
                bad_request("Fleet ship counts must be positive and unique by type").into(),
            );
        }
    }
    Ok(FleetLaunchInput {
        user_id,
        universe_id,
        command_id: input.command_id,
        mission_type: input.mission,
        source_kind,
        origin_planet_id: input.origin_planet_id,
        origin_moon_id: input.origin_moon_id,
        target_kind: input.target_kind,
        target_galaxy: input.target_galaxy,
        target_system: input.target_system,
        target_position: input.target_position,
        acs_group_id: None,
        ships,
        cargo_metal: input.cargo.metal,
        cargo_crystal: input.cargo.crystal,
        cargo_deuterium: input.cargo.deuterium,
        speed_percent: input.speed_percent,
        hold_seconds: input.hold_seconds,
    })
}

pub(super) fn preview_payload(preview: &FleetPreview) -> serde_json::Value {
    let mut payload = serde_json::json!({
        "now": preview.now_unix,
        "arrivesAt": preview.arrives_at_unix,
        "returnsAt": preview.returns_at_unix,
        "latestDepartureAt": preview.latest_departure_unix,
        "distance": preview.distance,
        "fleetSpeed": preview.fleet_speed,
        "durationSeconds": preview.duration_seconds,
        "holdSeconds": preview.hold_seconds,
        "fuelRequired": preview.fuel_required,
        "cargoCapacity": preview.cargo_capacity,
        "freeCargo": preview.free_cargo
    });
    if let Some(percent) = preview.black_hole_percent.filter(|chance| *chance > 0) {
        payload["blackHolePercent"] = percent.into();
    }
    payload
}

pub(super) fn fleet_payload(fleet: FleetMissionRow, now: i64, detailed: bool) -> serde_json::Value {
    let total_ships = fleet.ships.values().copied().sum::<i64>();
    let ships = fleet
        .ships
        .iter()
        .map(|(ship_type, count)| serde_json::json!({"shipType": ship_type, "count": count}))
        .collect::<Vec<_>>();
    let mut payload = serde_json::json!({
        "fleetId": fleet.id,
        "commandId": fleet.command_id,
        "mission": fleet.mission_type,
        "status": fleet.status,
        "ships": if detailed { serde_json::Value::Array(ships) } else { serde_json::Value::Null },
        "totalShips": total_ships,
        "origin": format!("[{}:{}:{}]", fleet.origin_galaxy, fleet.origin_system, fleet.origin_position),
        "destination": format!("[{}:{}:{}]", fleet.target_galaxy, fleet.target_system, fleet.target_position),
        "originKind": fleet.origin_kind,
        "targetKind": fleet.target_kind,
        "groupId": fleet.acs_group_id,
        "departedAt": fleet.departed_at_unix,
        "arrivesAt": fleet.arrives_at_unix,
        "returnsAt": fleet.returns_at_unix,
        "phaseDueAt": fleet.phase_due_at_unix,
        "etaSeconds": fleet.phase_due_at_unix.saturating_sub(now).max(0),
        "speedPercent": fleet.applied_speed_percent,
        "holdSeconds": fleet.hold_seconds,
        "fuelConsumed": fleet.fuel_consumed,
        "cargo": {"metal": fleet.cargo_metal, "crystal": fleet.cargo_crystal, "deuterium": fleet.cargo_deuterium},
        "result": if detailed { fleet.result } else { serde_json::Value::Null }
    });
    if !detailed {
        payload
            .as_object_mut()
            .expect("fleet payload object")
            .remove("ships");
        payload
            .as_object_mut()
            .expect("fleet payload object")
            .remove("result");
    }
    payload
}

fn event_payload(event: FleetMissionEventRow) -> serde_json::Value {
    serde_json::json!({
        "sequence": event.sequence,
        "eventKey": event.event_key,
        "eventType": event.event_type,
        "phaseGeneration": event.phase_generation,
        "actorUserId": event.actor_user_id,
        "payload": event.payload,
        "occurredAt": event.occurred_at_unix
    })
}

fn canonical_ship_type(value: &str) -> Option<&'static str> {
    match value
        .trim()
        .to_ascii_lowercase()
        .replace(['-', '_', ' '], "")
        .as_str()
    {
        "smallcargo" => Some("small_cargo"),
        "largecargo" => Some("large_cargo"),
        "lightfighter" => Some("light_fighter"),
        "heavyfighter" => Some("heavy_fighter"),
        "cruiser" => Some("cruiser"),
        "battleship" => Some("battleship"),
        "battlecruiser" => Some("battlecruiser"),
        "bomber" => Some("bomber"),
        "destroyer" => Some("destroyer"),
        "deathstar" => Some("deathstar"),
        "recycler" => Some("recycler"),
        "salvager" => Some("salvager"),
        "surveyor" => Some("surveyor"),
        "espionageprobe" => Some("espionage_probe"),
        "colonyship" => Some("colony_ship"),
        _ => None,
    }
}

pub(super) fn fleet_error_response(error: FleetWriteError) -> Response {
    match error {
        FleetWriteError::NotFound => not_found("Fleet source or target not found"),
        FleetWriteError::IdempotencyConflict => conflict(&error.to_string()),
        FleetWriteError::Retryable(_) | FleetWriteError::Database(_) => repository_unavailable(),
        FleetWriteError::RateLimited {
            retry_after_seconds,
        } => (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after_seconds.to_string())],
            Json(crate::refusals::body(&error.to_string())),
        )
            .into_response(),
        FleetWriteError::UniverseMerging(ref merge) => {
            super::universe::merging_refusal(merge, &error.to_string())
        }
        FleetWriteError::UniverseNotOnline(access) => super::universe::not_playable(*access),
        FleetWriteError::AccountTooNew(_) => {
            crate::response::refused(StatusCode::FORBIDDEN, &error.to_string())
        }
        FleetWriteError::EmailUnverified => crate::auth_guard::refusal(
            StatusCode::FORBIDDEN,
            "email_unverified",
            &error.to_string(),
        ),
        FleetWriteError::Restricted
        | FleetWriteError::VacationMode
        | FleetWriteError::Invalid(_)
        | FleetWriteError::TargetProtected
        | FleetWriteError::FleetSlotsExhausted
        | FleetWriteError::InsufficientShips
        | FleetWriteError::InsufficientResources => bad_request(&error.to_string()),
    }
}

pub(super) fn repository_unavailable() -> Response {
    service_unavailable("Fleet repository is unavailable")
}

pub(super) fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_ship_names_accept_ui_and_database_forms() {
        assert_eq!(canonical_ship_type("smallCargo"), Some("small_cargo"));
        assert_eq!(canonical_ship_type("battle_cruiser"), Some("battlecruiser"));
        assert_eq!(canonical_ship_type("solarSatellite"), None);
        assert_eq!(canonical_ship_type("excavator"), None);
        assert_eq!(canonical_ship_type("salvager"), Some("salvager"));
        assert_eq!(canonical_ship_type("surveyor"), Some("surveyor"));
    }

    #[test]
    fn launch_contract_rejects_unknown_or_client_derived_fields() {
        let base = serde_json::json!({
            "commandId": "command-1",
            "mission": "transport",
            "originPlanetId": "1",
            "targetKind": "planet",
            "targetGalaxy": 1,
            "targetSystem": 2,
            "targetPosition": 3,
            "ships": [{"shipType": "smallCargo", "count": 1}],
            "cargo": {"metal": 0, "crystal": 0, "deuterium": 0},
            "speedPercent": 100,
            "fuelConsumed": 1
        });
        assert!(serde_json::from_value::<FleetSendRequest>(base).is_err());
        let bad_ship = serde_json::json!({
            "commandId": "command-2",
            "mission": "transport",
            "originPlanetId": "1",
            "targetKind": "planet",
            "targetGalaxy": 1,
            "targetSystem": 2,
            "targetPosition": 3,
            "ships": [{"shipType": "smallCargo", "count": 1, "combatPower": 4}]
        });
        assert!(serde_json::from_value::<FleetSendRequest>(bad_ship).is_err());
    }
}
