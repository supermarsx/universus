//! Giving up a colony (PLN-009).
//!
//! The planet is deleted, and with it its moon, stock, units, buildings, orders
//! and space dock. Nothing is refunded, and the score falls by what the finished
//! buildings and the units had given. Debris is nobody's and stays.
//!
//! * The first planet of a player cannot be given up. It is where fleets,
//!   listings and payouts go that have lost their own planet.
//! * Own fleets to or from the planet or its moon block it, whatever their
//!   mission, and so do own missiles in flight from it, open trades and research
//!   that uses its laboratory.
//! * Fleets of other players do not, or a single probe could hold a planet, and
//!   the refusal would tell of a spy. They find nothing and fly home with all
//!   they carry, also if the place has been settled again. Their missiles cannot
//!   turn round and are lost.
//! * Finished fleets and battle reports stay. They know the coordinates; only
//!   their reference to the planet is cleared.
//!
//! Lock order: fleets and missiles under way to the planet, the player, the
//! planet, its moon.
//! Whoever attacks, trades with or launches from the planet locks its owner, so
//! none of them can begin while the player is locked here.

use std::collections::BTreeMap;

use game_economy::Unit;
use serde_json::Value;
use tokio_postgres::types::Json;

use super::buildings::spent_on_buildings;
use super::commands::{keep_answer, take_key, OrderCommand};
use super::score::{change_score, lower_score_for_units};
use super::settle::{lock_planet, map_planet_row, planet_select_sql};
use super::site::Site;
use super::types::{
    describe_db_error, map_write_db_error, parse_id, GameplayCompletionKind, GameplayPlanetRow,
    GameplayWriteError,
};
use super::vacation::GameplayBlockingFleet;
use crate::cached::{Cached, Transaction};
use crate::config::load_balance_for;
use crate::fleet::launch::lock_launch_account;
use crate::fleet::trade::delivery_site;
use crate::fleet::types::FleetWriteError;
use crate::moons::{read_moons, MoonFilter};
use crate::{planet_has_open_trade, Database, MoonRow};

/// A deadlock undoes everything, so the same request can simply run again.
const ATTEMPTS: usize = 3;

/// What goes with a colony. Planet and moon are counted together.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ColonyLosses {
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    pub ships: BTreeMap<String, i64>,
    pub defences: BTreeMap<String, i64>,
    pub missiles: BTreeMap<String, i64>,
    /// Levels on the planet.
    pub buildings: BTreeMap<String, i32>,
    pub moon_buildings: BTreeMap<String, i32>,
    /// Orders for buildings and units, on the planet and the moon.
    pub open_orders: i64,
    /// Points the player loses, 0 or more.
    pub points: i64,
}

/// Why a colony cannot be given up now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AbandonBlocker {
    /// The player's first planet, which may also be the last.
    HomePlanet,
    /// Own fleets to or from the planet or its moon, and own missiles from it.
    FleetsInFlight(Vec<GameplayBlockingFleet>),
    /// An open listing or a running delivery.
    OpenTrade,
    /// Research runs on the planet or uses its laboratory.
    ResearchRunning,
    UniverseInMaintenance,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbandonPreview {
    pub planet_id: i32,
    pub name: String,
    pub coordinates: (i32, i32, i32),
    pub moon_name: Option<String>,
    pub losses: ColonyLosses,
    /// Empty if the colony can be given up.
    pub blockers: Vec<AbandonBlocker>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AbandonError {
    NotFound,
    /// The account may not act: banned, locked or restricted.
    Restricted,
    Vacation,
    Blocked(Vec<AbandonBlocker>),
    /// The key of the request is not valid, or belongs to another order.
    BadKey(String),
    /// Someone else changed the same rows; nothing was stored.
    Retryable(String),
    Database(String),
}

/// The key of a request and how its answer is made, if it has one.
type RememberColony<'a> = Option<(
    &'a OrderCommand,
    &'a (dyn Fn(AbandonPreview) -> Value + Send + Sync),
)>;

impl From<GameplayWriteError> for AbandonError {
    fn from(error: GameplayWriteError) -> Self {
        match error {
            GameplayWriteError::NotFound => Self::NotFound,
            GameplayWriteError::Conflict(message) => Self::BadKey(message),
            GameplayWriteError::Retryable(message) => Self::Retryable(message),
            GameplayWriteError::Database(message) => Self::Database(message),
            other => Self::Database(format!("{other:?}")),
        }
    }
}

impl From<FleetWriteError> for AbandonError {
    fn from(error: FleetWriteError) -> Self {
        match error {
            FleetWriteError::NotFound => Self::NotFound,
            FleetWriteError::Restricted => Self::Restricted,
            FleetWriteError::VacationMode => Self::Vacation,
            FleetWriteError::Retryable(message) => Self::Retryable(message),
            other => Self::Database(other.to_string()),
        }
    }
}

impl From<tokio_postgres::Error> for AbandonError {
    fn from(error: tokio_postgres::Error) -> Self {
        map_write_db_error(error).into()
    }
}

impl Database {
    /// What giving up the colony would cost, and what stands against it. Nothing
    /// is changed.
    pub async fn preview_abandon_colony(
        &self,
        user_id: &str,
        planet_id: &str,
    ) -> Result<AbandonPreview, AbandonError> {
        self.abandon(user_id, planet_id, None).await
    }

    /// Give up a colony. The caller has confirmed the password.
    pub async fn abandon_colony(
        &self,
        user_id: &str,
        planet_id: &str,
    ) -> Result<AbandonPreview, AbandonError> {
        self.abandon(user_id, planet_id, Some(None)).await
    }

    /// As [`Self::abandon_colony`], once for each key. A second request gets the
    /// answer of the first.
    pub async fn abandon_colony_once(
        &self,
        user_id: &str,
        planet_id: &str,
        command: Option<&OrderCommand>,
        answer: &(dyn Fn(AbandonPreview) -> Value + Send + Sync),
    ) -> Result<Value, AbandonError> {
        if let Some(earlier) = self.order_answer(command).await? {
            return Ok(earlier);
        }
        let remember = command.map(|command| (command, answer));
        match self.abandon(user_id, planet_id, Some(remember)).await {
            Ok(colony) => Ok(answer(colony)),
            // The other request with this key was faster.
            Err(error) => self.order_answer(command).await?.ok_or(error),
        }
    }

    /// `commit` is `None` for a preview, and otherwise what to remember.
    async fn abandon(
        &self,
        user_id: &str,
        planet_id: &str,
        commit: Option<RememberColony<'_>>,
    ) -> Result<AbandonPreview, AbandonError> {
        let (user_id, planet_id) = (parse_id(user_id)?, parse_id(planet_id)?);
        let mut attempt = 1;
        loop {
            match self.try_abandon(user_id, planet_id, commit).await {
                Err(AbandonError::Retryable(_)) if attempt < ATTEMPTS => attempt += 1,
                result => return result,
            }
        }
    }

    async fn try_abandon(
        &self,
        user_id: i32,
        planet_id: i32,
        commit: Option<RememberColony<'_>>,
    ) -> Result<AbandonPreview, AbandonError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| AbandonError::Database(error.to_string()))?;
        let transaction = client.transaction().await?;
        let remember = commit.flatten();
        take_key(&transaction, remember.map(|(command, _)| command)).await?;
        let universe_id = transaction
            .query_opt(
                "SELECT universe_id FROM planets WHERE id = $1 AND user_id = $2",
                &[&planet_id, &user_id],
            )
            .await?
            .ok_or(AbandonError::NotFound)?
            .get::<_, i64>("universe_id");
        // An arrival holds its fleet, and an impact its missiles, while it waits
        // for the player. It must end first, because their references to the
        // planet are changed below.
        transaction
            .query(
                "SELECT id FROM fleets
                 WHERE status IN ('outbound', 'holding', 'returning')
                   AND (origin_planet_id = $1 OR target_planet_id = $1)
                 ORDER BY id FOR UPDATE",
                &[&planet_id],
            )
            .await?;
        transaction
            .query(
                "SELECT id FROM missile_attacks
                 WHERE status = 'in_flight'
                   AND (origin_planet_id = $1 OR target_planet_id = $1)
                 ORDER BY id FOR UPDATE",
                &[&planet_id],
            )
            .await?;
        let site = delivery_site(user_id, universe_id, planet_id);
        lock_launch_account(&transaction, &site).await?;

        let (preview, moon_ids) = survey(&transaction, user_id, universe_id, planet_id).await?;
        if commit.is_none() {
            transaction.rollback().await?;
            return Ok(preview);
        }
        if !preview.blockers.is_empty() {
            return Err(AbandonError::Blocked(preview.blockers));
        }
        delete_planet(&transaction, user_id, universe_id, &preview, moon_ids).await?;
        if let Some((command, answer)) = remember {
            keep_answer(&transaction, command, answer(preview.clone())).await?;
        }
        transaction.commit().await?;
        Ok(preview)
    }
}

/// Lock the planet and its moon, find what would be lost, and lower the score.
/// Returns the ids of standing and destroyed moons as well.
async fn survey(
    transaction: &Transaction<'_>,
    user_id: i32,
    universe_id: i64,
    planet_id: i32,
) -> Result<(AbandonPreview, Vec<i32>), AbandonError> {
    // Also brings the stock up to date.
    lock_planet(transaction, user_id, planet_id, None).await?;
    let moon_ids = transaction
        .query(
            "SELECT id FROM moons WHERE planet_id = $1 ORDER BY id FOR UPDATE",
            &[&planet_id],
        )
        .await?
        .iter()
        .map(|row| row.get("id"))
        .collect::<Vec<i32>>();
    let planet = map_planet_row(
        &transaction
            .query_one(
                &format!("{} WHERE id = $1", planet_select_sql()),
                &[&planet_id],
            )
            .await?,
    );
    let rules = load_balance_for(&**transaction, Some(universe_id))
        .await
        .map_err(|error| AbandonError::Database(error.to_string()))?
        .moon;
    let moon = read_moons(
        &**transaction,
        user_id,
        MoonFilter::Planet(planet_id),
        &rules,
    )
    .await?
    .pop();
    let blockers = find_blockers(transaction, user_id, universe_id, planet_id).await?;
    let mut losses = losses_of(&planet, moon.as_ref());
    losses.open_orders = transaction
        .query_one(
            "SELECT (SELECT COUNT(*) FROM construction_queue
                     WHERE status IN ('queued', 'processing', 'waiting')
                       AND (planet_id = $1 OR moon_id = ANY($2)))
                  + (SELECT COUNT(*) FROM shipyard_queue
                     WHERE status IN ('queued', 'processing', 'waiting')
                       AND (planet_id = $1 OR moon_id = ANY($2))) AS open",
            &[&planet_id, &moon_ids],
        )
        .await?
        .get("open");
    losses.points = lower_score(transaction, user_id, planet_id, moon.as_ref(), &losses).await?;
    Ok((
        AbandonPreview {
            planet_id,
            name: planet.name,
            coordinates: (planet.galaxy, planet.system, planet.position),
            moon_name: moon.map(|moon| moon.name),
            losses,
            blockers,
        },
        moon_ids,
    ))
}

fn losses_of(planet: &GameplayPlanetRow, moon: Option<&MoonRow>) -> ColonyLosses {
    let mut losses = ColonyLosses {
        metal: planet.metal,
        crystal: planet.crystal,
        deuterium: planet.deuterium,
        ships: planet.ships.clone(),
        defences: planet.defences.clone(),
        missiles: planet.missiles.clone(),
        buildings: planet.buildings.clone(),
        ..ColonyLosses::default()
    };
    if let Some(moon) = moon {
        losses.metal += moon.metal;
        losses.crystal += moon.crystal;
        losses.deuterium += moon.deuterium;
        for (lost, here) in [
            (&mut losses.ships, &moon.ships),
            (&mut losses.defences, &moon.defences),
        ] {
            for (unit, count) in here {
                *lost.entry(unit.clone()).or_default() += count;
            }
        }
        losses.moon_buildings = moon.buildings.clone();
    }
    for units in [
        &mut losses.ships,
        &mut losses.defences,
        &mut losses.missiles,
    ] {
        units.retain(|_, count| *count > 0);
    }
    for levels in [&mut losses.buildings, &mut losses.moon_buildings] {
        levels.retain(|_, level| *level > 0);
    }
    losses
}

/// Ships that wait in the space dock gave up their points in the battle.
async fn lower_score(
    transaction: &Transaction<'_>,
    user_id: i32,
    planet_id: i32,
    moon: Option<&MoonRow>,
    losses: &ColonyLosses,
) -> Result<i64, AbandonError> {
    let mut spent = spent_on_buildings(transaction, Site::Planet(planet_id)).await?;
    if let Some(moon) = moon {
        spent += spent_on_buildings(transaction, Site::Moon(moon.id)).await?;
    }
    let units = losses
        .ships
        .iter()
        .chain(&losses.defences)
        .chain(&losses.missiles)
        .map(|(key, count)| {
            Unit::parse(key)
                .map(|unit| (unit, *count))
                .map_err(|error| AbandonError::Database(error.to_string()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let buildings = change_score(
        transaction,
        user_id,
        GameplayCompletionKind::Building,
        -spent,
    )
    .await?;
    let units = lower_score_for_units(transaction, user_id, &units).await?;
    Ok(-(buildings + units))
}

/// The caller holds the player and the planet.
async fn find_blockers(
    transaction: &Transaction<'_>,
    user_id: i32,
    universe_id: i64,
    planet_id: i32,
) -> Result<Vec<AbandonBlocker>, AbandonError> {
    let mut blockers = Vec::new();
    let row = transaction
        .query_one(
            "SELECT (SELECT id FROM planets WHERE user_id = $1
                     ORDER BY created_at, id LIMIT 1) = $2 AS is_home,
                    universe_is_held($3) AS held,
                    EXISTS (SELECT 1 FROM research_queue
                            WHERE user_id = $1 AND status IN ('queued', 'processing')
                              AND (planet_id = $2 OR $2 = ANY(linked_planet_ids))) AS research",
            &[&user_id, &planet_id, &universe_id],
        )
        .await?;
    if row.get("is_home") {
        blockers.push(AbandonBlocker::HomePlanet);
    }
    if row.get("held") {
        blockers.push(AbandonBlocker::UniverseInMaintenance);
    }
    let fleets = own_fleets(transaction, user_id, planet_id).await?;
    if !fleets.is_empty() {
        blockers.push(AbandonBlocker::FleetsInFlight(fleets));
    }
    if planet_has_open_trade(&**transaction, planet_id)
        .await
        .map_err(|error| AbandonError::Database(error.to_string()))?
    {
        blockers.push(AbandonBlocker::OpenTrade);
    }
    if row.get("research") {
        blockers.push(AbandonBlocker::ResearchRunning);
    }
    Ok(blockers)
}

/// A fleet from or to a moon names the planet below as well. Trade and treasury
/// deliveries are fleets too. Missiles are listed after the fleets.
async fn own_fleets(
    transaction: &Transaction<'_>,
    user_id: i32,
    planet_id: i32,
) -> Result<Vec<GameplayBlockingFleet>, AbandonError> {
    let rows = transaction
        .query(
            "SELECT id::TEXT AS id, mission_type, status,
                    target_galaxy, target_system, target_position
             FROM (SELECT id, mission_type, status, FALSE AS is_missile,
                          target_galaxy, target_system, target_position
                   FROM fleets
                   WHERE user_id = $1 AND status IN ('outbound', 'holding', 'returning')
                     AND (origin_planet_id = $2 OR target_planet_id = $2)
                   UNION ALL
                   SELECT id, 'missile_attack', 'outbound', TRUE,
                          target_galaxy, target_system, target_position
                   FROM missile_attacks
                   WHERE attacker_id = $1 AND status = 'in_flight'
                     AND origin_planet_id = $2) AS moving
             ORDER BY is_missile, moving.id",
            &[&user_id, &planet_id],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|row| GameplayBlockingFleet {
            fleet_id: row.get("id"),
            mission: row.get("mission_type"),
            status: row.get("status"),
            target: (
                row.get("target_galaxy"),
                row.get("target_system"),
                row.get("target_position"),
            ),
        })
        .collect())
}

async fn delete_planet(
    transaction: &Transaction<'_>,
    user_id: i32,
    universe_id: i64,
    colony: &AbandonPreview,
    moon_ids: Vec<i32>,
) -> Result<(), AbandonError> {
    let planet_id = colony.planet_id;
    let (galaxy, system, position) = colony.coordinates;
    let losses = &colony.losses;
    let lost = serde_json::json!({
        "metal": losses.metal,
        "crystal": losses.crystal,
        "deuterium": losses.deuterium,
        "ships": losses.ships,
        "defences": losses.defences,
        "missiles": losses.missiles,
        "buildings": losses.buildings,
        "moonBuildings": losses.moon_buildings,
        "openOrders": losses.open_orders
    });
    // The database lets go of the references only for a planet in this table.
    transaction
        .execute(
            "INSERT INTO planet_abandonments
                (universe_id, user_id, planet_id, galaxy, system, position, had_moon,
                 lost, points_lost)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            &[
                &universe_id,
                &user_id,
                &planet_id,
                &galaxy,
                &system,
                &position,
                &colony.moon_name.is_some(),
                &Json(&lost),
                &losses.points,
            ],
        )
        .await?;
    // One update for all references: a fleet can name the place several times,
    // and each update checks those that remain.
    transaction
        .execute(
            "UPDATE fleets
             SET origin_planet_id = NULLIF(origin_planet_id, $1),
                 origin_moon_id = CASE WHEN origin_planet_id = $1 THEN NULL
                                       ELSE origin_moon_id END,
                 target_planet_id = NULLIF(target_planet_id, $1),
                 target_moon_id = CASE WHEN target_planet_id = $1 THEN NULL
                                       ELSE target_moon_id END,
                 target_abandoned = target_abandoned
                     OR COALESCE(target_planet_id = $1, FALSE)
             WHERE origin_planet_id = $1 OR target_planet_id = $1",
            &[&planet_id],
        )
        .await?;
    transaction
        .execute(
            "UPDATE combat_reports
             SET target_planet_id = NULL, target_moon_id = NULL, target_abandoned = TRUE
             WHERE target_planet_id = $1",
            &[&planet_id],
        )
        .await?;
    let deleted = transaction
        .execute(
            "DELETE FROM planets WHERE id = $1 AND user_id = $2",
            &[&planet_id, &user_id],
        )
        .await
        .map_err(|error| {
            tracing::error!(
                planet_id,
                ?moon_ids,
                error = %describe_db_error(&error),
                "a colony could not be deleted"
            );
            AbandonError::from(error)
        })?;
    if deleted == 1 {
        Ok(())
    } else {
        Err(AbandonError::Database(
            "the planet disappeared while it was locked".to_string(),
        ))
    }
}
