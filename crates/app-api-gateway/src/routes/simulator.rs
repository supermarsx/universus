//! The battle simulator (CMB-020): fleets a player only thinks about, under the
//! rules and settings of real battles.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::extract::rejection::JsonRejection;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::post;
use axum::{Extension, Json, Router};
use game_combat::{BattleReport, CombatTechnology, CombatantReport, PlanetStock};
use platform_db::{random_battle_seed, Database, SimulatedBattle, SimulatedFleet, SimulationError};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::Semaphore;

use crate::auth_guard::{refusal, AuthUser};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, service_unavailable, success};

/// Battles fought at once in this process, so that some processors are always
/// left for the game. Others wait, but not for long.
const AT_ONCE: usize = 2;
const LONGEST_WAIT: Duration = Duration::from_secs(5);

static FREE: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(AT_ONCE)));

pub const POLICIES: &[RouteAuthorization] =
    &[rule!("POST", "/api/combat/simulate", ActorPolicy::Player)];

pub fn router() -> Router {
    Router::new().route("/api/combat/simulate", post(simulate_handler))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Fleet {
    units: BTreeMap<String, i64>,
    #[serde(default)]
    weapons: i32,
    #[serde(default)]
    shielding: i32,
    #[serde(default)]
    armour: i32,
    /// What is in the holds already.
    #[serde(default)]
    cargo: i64,
    #[serde(default)]
    admiral: bool,
    #[serde(default)]
    engineer: bool,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stock {
    #[serde(default)]
    metal: i64,
    #[serde(default)]
    crystal: i64,
    #[serde(default)]
    deuterium: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wanted {
    attackers: Vec<Fleet>,
    /// First the garrison of the target.
    defenders: Vec<Fleet>,
    #[serde(default)]
    stock: Stock,
    #[serde(default)]
    protection: bool,
}

impl From<Fleet> for SimulatedFleet {
    fn from(fleet: Fleet) -> Self {
        Self {
            units: fleet.units,
            technology: CombatTechnology {
                weapons: fleet.weapons,
                shielding: fleet.shielding,
                armour: fleet.armour,
            },
            cargo: fleet.cargo,
            admiral: fleet.admiral,
            engineer: fleet.engineer,
        }
    }
}

fn failed(error: SimulationError) -> Response {
    let status = StatusCode::BAD_REQUEST;
    match error {
        SimulationError::Invalid(text) => refusal(status, "invalid", &text),
        SimulationError::TooLarge(text) => refusal(status, "too_large", &text),
        SimulationError::Database(error) => {
            tracing::error!(%error, "a battle could not be simulated");
            service_unavailable("The simulator is temporarily unavailable")
        }
    }
}

async fn simulate_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    body: Result<Json<Wanted>, JsonRejection>,
) -> Response {
    let Ok(Json(wanted)) = body else {
        return bad_request("attackers and defenders are required");
    };
    let wanted = SimulatedBattle {
        attackers: wanted.attackers.into_iter().map(Into::into).collect(),
        defenders: wanted.defenders.into_iter().map(Into::into).collect(),
        stock: PlanetStock {
            metal: wanted.stock.metal,
            crystal: wanted.stock.crystal,
            deuterium: wanted.stock.deuterium,
        },
        protection: wanted.protection,
    };
    if let Err(error) = wanted.check() {
        return failed(error);
    }
    // Without the settings of the game there is no answer, rather than a wrong one.
    let Some(database) = database else {
        return service_unavailable("The simulator is temporarily unavailable");
    };
    let prepared = match database
        .prepare_simulation_in(&wanted, user.universe_id)
        .await
    {
        Ok(prepared) => prepared,
        Err(error) => return failed(error),
    };
    let Ok(Ok(permit)) =
        tokio::time::timeout(LONGEST_WAIT, Arc::clone(&FREE).acquire_owned()).await
    else {
        return service_unavailable("The simulator is busy. Try again in a moment");
    };
    let fought = tokio::task::spawn_blocking(move || {
        // Kept until the end, also if nobody waits for the answer any more.
        let _permit = permit;
        let report = prepared.fight(&random_battle_seed())?;
        let chance = prepared.moon_chance(&report);
        Ok::<_, SimulationError>((report, chance))
    })
    .await;
    match fought {
        Ok(Ok((report, moon_chance))) => success(result(&report, moon_chance)),
        Ok(Err(error)) => failed(error),
        Err(error) => failed(SimulationError::Database(error.to_string())),
    }
}

fn fleet(report: &CombatantReport) -> Value {
    let units = report
        .units
        .iter()
        .map(|(unit, outcome)| (unit.key().to_string(), json!(outcome)))
        .collect::<serde_json::Map<_, _>>();
    json!({ "units": units, "loot": report.loot })
}

fn result(report: &BattleReport, moon_chance: i32) -> Value {
    let side = |fleets: &[CombatantReport]| fleets.iter().map(fleet).collect::<Vec<_>>();
    json!({
        "winner": report.outcome,
        "rounds": report.rounds.len(),
        "attackers": side(&report.attackers),
        "defenders": side(&report.defenders),
        "loot": report.loot,
        "debris": report.debris,
        "moonChancePercent": moon_chance,
    })
}
