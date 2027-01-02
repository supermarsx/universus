//! One turn of a computer player: look, decide, write it down, do it.
//!
//! Everything it does goes through the functions behind the pages of the game,
//! so every rule, price and limit for people holds for bots (BOT-001).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use adapter_provider_bot::{
    decide_with_capabilities, worth, Action, Amounts, Decision, Fleet, MarketOffer, Offer, Place,
    Planet, Report, Target, World,
};
use game_economy::{Building, Location, Technology, Unit};
use platform_db::{
    quotes, BotPlan, BotTurn, CargoShips, Database, EspionageReportRow, FleetLaunchInput,
    FleetSourceKind, FleetWriteError, GameplayOrderContext, GameplayQueueInput, GameplayQueueRow,
    GameplayWriteError, MarketAcceptInput, MarketError, MarketFilter, MarketListingInput,
    BOT_TURN_SECONDS,
};
use serde::Serialize;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

/// Turns at the same time. Each holds one database connection and uses a
/// second one, of the sixteen that the service has.
pub const TURNS_AT_ONCE: usize = 4;

const GOODS: [&str; 3] = ["metal", "crystal", "deuterium"];
const EXPEDITION_SECONDS: i64 = 3_600;
/// Flights looked at in one turn before the bot does something else.
const FLIGHTS_TRIED: usize = 4;

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Played {
    /// Bots that had their turn.
    pub processed: u64,
    /// Turns with an order that the game accepted.
    pub acted: u64,
    pub refused: u64,
    /// Turns that ended with a fault. The bots try again later.
    pub failed: u64,
    /// Bots still waiting for their turn.
    pub remaining: i64,
    #[serde(rename = "unavailableShards")]
    pub unavailable_shards: Vec<String>,
}

enum Outcome {
    Rested,
    Acted,
    Refused,
}

/// Plays bots whose turn has come until none is left or `budget` is used up.
/// `places` limits the turns at once over all calls.
pub async fn play_due_bots(
    database: &Database,
    places: &Arc<Semaphore>,
    budget: Duration,
) -> Result<Played, String> {
    let deadline = Instant::now() + budget;
    let counts = Arc::new([(); 4].map(|()| AtomicU64::new(0)));
    let mut players = JoinSet::new();
    for _ in 0..TURNS_AT_ONCE {
        let (database, places, counts) = (database.clone(), places.clone(), counts.clone());
        players.spawn(platform_observability::http::branch(async move {
            while Instant::now() < deadline {
                let _place = places.acquire().await.map_err(|error| error.to_string())?;
                let Some(turn) = database.claim_bot_turn().await? else {
                    break;
                };
                let outcome = platform_observability::http::branch(async {
                    platform_observability::http::note_universe(turn.universe_id);
                    play(&database, turn).await
                })
                .await;
                let index = match outcome {
                    Ok(Outcome::Rested) => 0,
                    Ok(Outcome::Acted) => 1,
                    Ok(Outcome::Refused) => 2,
                    Err(()) => 3,
                };
                counts[index].fetch_add(1, Ordering::Relaxed);
            }
            Ok::<_, String>(())
        }));
    }
    while let Some(player) = players.join_next().await {
        player.map_err(|error| error.to_string())??;
    }
    let [rested, acted, refused, failed] =
        [0, 1, 2, 3].map(|one| counts[one].load(Ordering::Relaxed));
    Ok(Played {
        processed: rested + acted + refused + failed,
        acted,
        refused,
        failed,
        remaining: database.due_bots().await?,
        unavailable_shards: Vec::new(),
    })
}

async fn play(database: &Database, turn: BotTurn) -> Result<Outcome, ()> {
    let limit = Duration::from_secs(BOT_TURN_SECONDS.unsigned_abs());
    let result = tokio::time::timeout(limit, take_turn(database, &turn))
        .await
        .unwrap_or_else(|_| Err("the turn took too long".to_string()));
    let (user_id, number) = (turn.user_id, turn.turn);
    let ended = turn.finish(result.as_ref().err().map(String::as_str)).await;
    if let Err(cause) = result
        .as_ref()
        .err()
        .map_or(ended, |cause| Err(cause.clone()))
    {
        tracing::error!(bot = user_id, turn = number, %cause, "a bot's turn failed");
        return Err(());
    }
    result.map_err(|_| ())
}

async fn take_turn(database: &Database, turn: &BotTurn) -> Result<Outcome, String> {
    if turn.removing {
        database.remove_bot_step(turn).await?;
        return Ok(Outcome::Rested);
    }
    if turn.is_asleep() && !turn.alert {
        return Ok(Outcome::Rested);
    }
    let Some(mut view) = look(database, turn).await? else {
        return Ok(Outcome::Rested);
    };
    // Never let an optional errand preempt an incoming-attack response.
    // Spread the checks across accounts, while keeping one order per turn.
    let slot = (turn.turn + i64::from(turn.user_id)).rem_euclid(6);
    let threatened = turn.capabilities.defend
        && view
            .world
            .planets
            .iter()
            .any(|planet| planet.attack_in.is_some());
    if turn.alert && !threatened {
        // Recalled or resolved while claiming. No bonus turn for errands.
        return Ok(Outcome::Rested);
    }
    if !threatened {
        if slot == 0 && (turn.capabilities.alliance_create || turn.capabilities.alliance_join) {
            if let Some(choice) = crate::society::consider(database, turn).await? {
                return errand(database, turn, choice.plan(), choice.act(database, turn)).await;
            }
        }
        if slot == 1 && turn.capabilities.daily {
            let preview = database.bot_check_in(turn, None).await?;
            if preview["enabled"] == true && preview["claimed"] == false {
                let day = preview["day"].as_str().ok_or("missing reward day")?;
                let plan = BotPlan {
                    kind: "daily",
                    key: format!("daily:{day}"),
                    action: serde_json::json!({"day": day, "universeId": turn.universe_id}),
                    why: "daily_check_in",
                };
                return errand(database, turn, plan, async {
                    let result = database.bot_check_in(turn, Some(day)).await?;
                    if result["claimed"] == true {
                        Ok(())
                    } else {
                        Err("Daily reward unavailable".into())
                    }
                })
                .await;
            }
        }
        if slot == 2 && turn.capabilities.daily {
            if let Some(plan) = database.bot_matrix_plan(turn).await? {
                let level = plan.action["level"].as_i64().map(|value| value as i32);
                return errand(database, turn, plan, async {
                    if let Some(level) = level {
                        database
                            .claim_matrix_level(turn.user_id, level)
                            .await
                            .map_err(|e| e.to_string())?;
                    } else {
                        database
                            .visit_matrix(turn.user_id)
                            .await
                            .map_err(|e| e.to_string())?;
                    }
                    Ok(())
                })
                .await;
            }
        }
        if slot == 4 && (turn.capabilities.badges || turn.capabilities.avatar) {
            if let Some(choice) = crate::profile::plan(database, turn).await? {
                return errand(
                    database,
                    turn,
                    choice.plan(),
                    choice.perform(database, turn),
                )
                .await;
            }
        }
        if slot == 3 && turn.capabilities.shop && turn.capabilities.daily_shop_budget > 0 {
            if let Some(choice) = crate::shopping::consider(database, turn).await? {
                return errand(database, turn, choice.plan(), choice.act(database, turn)).await;
            }
        }
    }
    let decision = choose(database, turn, &mut view.world).await?;
    if turn.alert {
        // Early wake-ups authorize only defence at a threatened planet.
        let source = match &decision.action {
            Action::Launch { planet_id, .. } if decision.why == "saves_from_attack" => *planet_id,
            Action::Produce { planet_id, .. } if decision.why == "defends" => *planet_id,
            Action::Build { planet_id, .. } | Action::Research { planet_id, .. } => *planet_id,
            _ => return Ok(Outcome::Rested),
        };
        if !view
            .world
            .planets
            .iter()
            .any(|p| p.id == source && p.attack_in.is_some())
        {
            return Ok(Outcome::Rested);
        }
    }
    if decision.action == Action::Rest {
        return Ok(Outcome::Rested);
    }
    let mut plan = BotPlan {
        kind: decision.action.kind(),
        key: decision.action.key(),
        action: decision.action.facts(),
        why: decision.why,
    };
    if let Action::Launch {
        mission: "attack",
        target,
        ..
    } = &decision.action
    {
        let Some(report) = view.scouts.get(target) else {
            return Ok(Outcome::Rested);
        };
        plan.action["reportId"] = serde_json::json!(report);
    }
    if !database.plan_bot_turn(turn, &plan).await? {
        // Paused since the turn began.
        return Ok(Outcome::Rested);
    }
    match act(database, turn, &view, &decision.action).await {
        Ok(()) => {
            database.close_bot_turn(turn, None).await?;
            Ok(Outcome::Acted)
        }
        Err(Failure::Refused(reason)) => {
            database.close_bot_turn(turn, Some(&reason)).await?;
            Ok(Outcome::Refused)
        }
        // The plan stays open: the next turn finds out what became of it.
        Err(Failure::Fault(cause)) => Err(cause),
    }
}

async fn errand(
    database: &Database,
    turn: &BotTurn,
    plan: BotPlan,
    order: impl std::future::Future<Output = Result<(), String>>,
) -> Result<Outcome, String> {
    if !database.plan_bot_turn(turn, &plan).await? {
        return Ok(Outcome::Rested);
    }
    let result = order.await;
    database
        .close_bot_turn(turn, result.as_ref().err().map(String::as_str))
        .await?;
    Ok(if result.is_ok() {
        Outcome::Acted
    } else {
        Outcome::Refused
    })
}

/// Decides, and looks at a flight as the launch page does before it is ordered.
/// One that the game would refuse, or that is not worth its fuel, is struck out
/// and the bot decides again.
pub async fn choose(
    database: &Database,
    turn: &BotTurn,
    world: &mut World,
) -> Result<Decision, String> {
    for _ in 0..FLIGHTS_TRIED {
        let mut decision =
            decide_with_capabilities(world, &turn.profile, turn.turn, &turn.capabilities);
        let Some(mut input) = flight(turn, &decision.action) else {
            return Ok(decision);
        };
        let (mission, expected) = match &decision.action {
            Action::Launch {
                mission, expected, ..
            } => (*mission, *expected),
            _ => ("", 0),
        };
        let saving = decision.why == "saves_from_attack";
        if saving {
            // Quote the empty hold first. The exact free space includes
            // this universe's cargo multiplier, drive and holding fuel.
            input.cargo_metal = 0;
            input.cargo_crystal = 0;
            input.cargo_deuterium = 0;
        }
        match database.preview_fleet(input).await.map_err(Failure::from) {
            Ok(flight) => {
                if saving {
                    let Action::Launch {
                        planet_id, cargo, ..
                    } = &mut decision.action
                    else {
                        unreachable!()
                    };
                    let home = world
                        .planets
                        .iter()
                        .find(|p| p.id == *planet_id)
                        .ok_or("missing evacuation source")?;
                    let eta = home.attack_in.ok_or("missing incoming flight")?;
                    if flight
                        .returns_at_unix
                        .is_some_and(|at| at <= flight.now_unix + eta + 15)
                    {
                        world.avoid.insert(decision.action.key());
                        continue;
                    }
                    let mut space = flight.free_cargo;
                    let mut stock = home.stock;
                    stock[2] = stock[2].saturating_sub(flight.fuel_required);
                    for i in [2, 1, 0] {
                        cargo[i] = stock[i].min(space).max(0);
                        space -= cargo[i];
                    }
                    return Ok(decision);
                }
                let fuel: Amounts = [0, 0, flight.fuel_required];
                if expected == 0 || worth(&fuel) * 2 <= expected {
                    return Ok(decision);
                }
                tracing::debug!(bot = turn.user_id, mission, fuel = fuel[2], "not worth it");
            }
            Err(Failure::Refused(reason)) => {
                tracing::debug!(bot = turn.user_id, mission, %reason, "no such flight");
            }
            Err(Failure::Fault(cause)) => return Err(cause),
        }
        match mission {
            // Another place would cost as much.
            "colonize" => world.free_colony_slots = 0,
            "expedition" => world.free_expedition_slots = 0,
            _ => {
                world.avoid.insert(decision.action.key());
            }
        }
    }
    // Something on the ground instead.
    world.free_fleet_slots = 0;
    world.free_expedition_slots = 0;
    world.free_colony_slots = 0;
    let decision = decide_with_capabilities(world, &turn.profile, turn.turn, &turn.capabilities);
    Ok(match decision.action {
        Action::Launch { .. } => Decision {
            action: Action::Rest,
            why: "no_flight_possible",
        },
        _ => decision,
    })
}

// --- Look -------------------------------------------------------------------

pub struct View {
    pub world: World,
    scouts: BTreeMap<Place, i32>,
    contexts: BTreeMap<i32, GameplayOrderContext>,
    research: Option<GameplayOrderContext>,
}

fn place((galaxy, system, position): (i32, i32, i32)) -> Place {
    Place {
        galaxy,
        system,
        position,
    }
}

fn units<'a>(counts: impl IntoIterator<Item = (&'a String, &'a i64)>) -> BTreeMap<Unit, i64> {
    counts
        .into_iter()
        .filter(|(_, count)| **count > 0)
        .filter_map(|(key, count)| Some((Unit::parse(key).ok()?, *count)))
        .collect()
}

/// `None` if the account cannot act: vacation, a restriction, or no planet.
pub async fn look(database: &Database, turn: &BotTurn) -> Result<Option<View>, String> {
    let account = turn.user_id.to_string();
    let reach = 10 + 4 * i32::from(turn.profile.difficulty);
    let around = database
        .bot_surroundings(
            turn.user_id,
            turn.universe_id,
            turn.profile.personality.raids(),
            reach,
        )
        .await?;
    if around.on_vacation || around.restricted {
        return Ok(None);
    }
    let buildings = database
        .gameplay_construction_queue_for_user(&account)
        .await?;
    let research = database.gameplay_research_queue_for_user(&account).await?;
    let shipyard = database.gameplay_shipyard_queue_for_user(&account).await?;
    let laboratory = database.gameplay_research_context(&account).await?;

    let mut world = World {
        researching: !research.is_empty(),
        fleets: around
            .fleets
            .iter()
            .map(|fleet| Fleet {
                mission: fleet.mission.clone(),
                target: place(fleet.target),
                ships: units(&fleet.ships),
            })
            .collect(),
        free_fleet_slots: around.free_fleet_slots,
        free_expedition_slots: around.free_expedition_slots,
        free_colony_slots: around.free_colony_slots,
        debris: around
            .debris
            .iter()
            .map(|(at, amount)| (place(*at), *amount))
            .collect(),
        empty_places: around.empty_places.iter().copied().map(place).collect(),
        expedition_position: around.expedition_position,
        expedition_hold_seconds: EXPEDITION_SECONDS,
        avoid: around.avoid.into_iter().collect(),
        ..World::default()
    };
    if let Some(context) = &laboratory {
        world.max_units_per_order = context.economy.max_units_per_order;
        world.technologies = Technology::ALL
            .iter()
            .map(|one| (*one, context.research_level(*one)))
            .collect();
    }
    let mut contexts = BTreeMap::new();
    for row in database.gameplay_planets_for_user(&account).await? {
        let Some(context) = database.gameplay_order_context(&account, &row.id).await? else {
            continue;
        };
        let Some(flow) = database
            .gameplay_resource_projection_for_user(&account, &row.id)
            .await?
        else {
            continue;
        };
        let id: i32 = row.id.parse().map_err(|_| "a planet without a number")?;
        let here = |orders: &[GameplayQueueRow]| {
            orders
                .iter()
                .filter(|order| order.planet_id == row.id)
                .cloned()
                .collect::<Vec<_>>()
        };
        let mut producing = BTreeMap::new();
        for order in here(&shipyard) {
            if let Ok(unit) = Unit::parse(&order.item_type) {
                *producing.entry(unit).or_insert(0) +=
                    order.quantity.unwrap_or(0) - order.delivered.unwrap_or(0);
            }
        }
        let planet = &context.planet;
        world.planets.push(Planet {
            id,
            place: place((planet.galaxy, planet.system, planet.position)),
            stock: [planet.metal, planet.crystal, planet.deuterium],
            capacity: [
                flow.metal_storage,
                flow.crystal_storage,
                flow.deuterium_storage,
            ],
            per_hour: [
                flow.metal_per_hour,
                flow.crystal_per_hour,
                flow.deuterium_per_hour,
            ],
            energy: flow.energy_net,
            max_temperature: planet.temperature,
            levels: Building::ALL
                .iter()
                .map(|one| (*one, context.building_level(*one)))
                .collect(),
            units: units(planet.ships.iter().chain(&planet.defences)),
            building: here(&buildings)
                .iter()
                .filter_map(|order| Building::parse(&order.item_type).ok())
                .collect(),
            producing,
            buildings: Building::ALL
                .iter()
                .filter(|one| one.allowed_on(Location::Planet))
                .filter_map(|one| {
                    offer(*one, quotes::building_quote(&account, &context, *one).ok()?)
                })
                .collect(),
            research: laboratory
                .iter()
                .filter(|context| context.planet.id == row.id)
                .flat_map(|context| {
                    Technology::ALL.iter().filter_map(|one| {
                        offer(*one, quotes::research_quote(&account, context, *one).ok()?)
                    })
                })
                .collect(),
            shipyard: Unit::ALL
                .iter()
                .filter_map(|one| {
                    offer(*one, quotes::unit_quote(&account, &context, *one, 1).ok()?)
                })
                .collect(),
            attack_in: around
                .attacks
                .iter()
                .find(|(planet, _)| *planet == id)
                .map(|(_, seconds)| *seconds),
        });
        contexts.insert(id, context);
    }
    if world.planets.is_empty() {
        return Ok(None);
    }
    let mut scouts = BTreeMap::new();
    if turn.profile.personality.raids() && (turn.capabilities.attack || turn.capabilities.spy) {
        let reports = database
            .espionage_reports_for_user(&account, turn.universe_id, None, 50)
            .await?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_secs() as i64;
        world.targets = around
            .targets
            .iter()
            .map(|target| Target {
                place: place(target.place),
                report: reports
                    .iter()
                    .find(|report| {
                        Some(report.id) == target.report_id
                            && report.target_kind == "planet"
                            && (report.galaxy, report.system, report.position) == target.place
                    })
                    .map(|report| {
                        scouts.insert(place(target.place), report.id);
                        read_report(report, now)
                    }),
            })
            .collect();
    }
    if turn.capabilities.trade
        && around.trade_movement.is_some()
        && adapter_provider_bot::checks_market(&turn.profile, turn.turn)
    {
        let own = database
            .own_market_listings(turn.user_id)
            .await
            .map_err(|e| e.to_string())?;
        let can_ship = world.free_fleet_slots > 0
            && world.planets.iter().any(|planet| {
                planet.attack_in.is_none()
                    && planet.stock[2] > 0
                    && (planet.count(Unit::SmallCargo) > 0 || planet.count(Unit::LargeCargo) > 0)
            });
        if own.is_empty() && !can_ship {
            return Ok(Some(View {
                scouts,
                world,
                contexts,
                research: laboratory,
            }));
        }
        let kind = |name: &str| GOODS.iter().position(|one| *one == name);
        let filter = MarketFilter {
            page: 1,
            page_size: 50,
            ..MarketFilter::default()
        };
        // Each turn holds a worker connection and borrows just one more.
        let (offers, _) = database
            .market_listings(turn.user_id, &filter)
            .await
            .map_err(|e| e.to_string())?;
        let history = database
            .market_intelligence(turn.user_id)
            .await
            .map_err(|e| e.to_string())?;
        let terms = |listing: &platform_db::MarketListingRow| {
            Some(MarketOffer {
                id: listing.id,
                gives: kind(&listing.offered_resource)?,
                gives_amount: listing.offered_amount,
                wants: kind(&listing.wanted_resource)?,
                wants_amount: listing.wanted_amount,
            })
        };
        world.market = offers
            .iter()
            .filter(|l| l.seller_id != turn.user_id)
            .filter_map(terms)
            .collect();
        crate::market_fuel::estimate(&mut world, &offers, around.trade_movement);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_secs() as i64;
        world.own_listings = own.len() as i64;
        world.standing = own
            .iter()
            .filter_map(|l| {
                Some(adapter_provider_bot::StandingOffer {
                    planet_id: l.planet_id?,
                    terms: terms(l)?,
                    age: now - l.created_at_unix,
                    since_change: now - l.repriced_at_unix.unwrap_or(l.created_at_unix),
                    remaining: l.expires_at_unix - now,
                    fee: l.fee_amount,
                    reserved: l.fuel_reserved,
                })
            })
            .collect();
        for row in history {
            if let (Some(a), Some(b)) = (kind(&row.offered_resource), kind(&row.wanted_resource)) {
                world.market_history.insert(
                    (a, b),
                    adapter_provider_bot::PairHistory {
                        supply: row.supply,
                        demand: row.demand,
                        open_count: row.open_count,
                        ask_milli: row.ask_milli,
                        recent_trades: row.recent_trades,
                        previous_trades: row.previous_trades,
                        recent_price_milli: row.recent_price_milli,
                        previous_price_milli: row.previous_price_milli,
                        own_sales: row.own_sales,
                        own_expired: row.own_expired,
                        own_cancelled: row.own_cancelled,
                        fee_percent_milli: row.fee_percent_milli,
                        ratio_factor_milli: row.ratio_factor_milli,
                    },
                );
            }
        }
    }
    Ok(Some(View {
        scouts,
        world,
        contexts,
        research: laboratory,
    }))
}

fn offer<T>(item: T, quote: GameplayQueueInput) -> Option<Offer<T>> {
    let cost = game_economy::Cost {
        metal: quote.metal_cost,
        crystal: quote.crystal_cost,
        deuterium: quote.deuterium_cost,
        energy: quote.energy_required,
    };
    Some(Offer { item, cost })
}

fn read_report(report: &EspionageReportRow, now: i64) -> Report {
    let counts = |seen: &Option<serde_json::Value>| {
        let mut units = BTreeMap::new();
        for (key, value) in seen.as_ref()?.as_object()? {
            let count = value.as_i64().filter(|n| *n >= 0)?;
            if count > 0 {
                units.insert(Unit::parse(key).ok()?, count);
            }
        }
        Some(units)
    };
    Report {
        age_seconds: (now - report.created_at_unix).max(0),
        stock: GOODS.map(|one| report.resources[one].as_i64().unwrap_or(0)),
        ships: counts(&report.ships),
        defences: counts(&report.defenses),
    }
}

// --- Act --------------------------------------------------------------------

enum Failure {
    /// The game said no. Nothing has changed.
    Refused(String),
    /// Nobody knows whether anything has changed.
    Fault(String),
}

impl From<GameplayWriteError> for Failure {
    fn from(error: GameplayWriteError) -> Self {
        match error {
            GameplayWriteError::Database(cause) | GameplayWriteError::Retryable(cause) => {
                Self::Fault(cause)
            }
            other => Self::Refused(format!("{other:?}")),
        }
    }
}

impl From<FleetWriteError> for Failure {
    fn from(error: FleetWriteError) -> Self {
        match error {
            FleetWriteError::Database(cause) | FleetWriteError::Retryable(cause) => {
                Self::Fault(cause)
            }
            other => Self::Refused(other.to_string()),
        }
    }
}

impl From<MarketError> for Failure {
    fn from(error: MarketError) -> Self {
        match error {
            MarketError::Database(cause) | MarketError::Retryable(cause) => Self::Fault(cause),
            other => Self::Refused(other.to_string()),
        }
    }
}

impl From<quotes::CatalogError> for Failure {
    fn from(error: quotes::CatalogError) -> Self {
        Self::Refused(error.to_string())
    }
}

async fn act(
    database: &Database,
    turn: &BotTurn,
    view: &View,
    action: &Action,
) -> Result<(), Failure> {
    let account = turn.user_id.to_string();
    let context = |planet: &i32| {
        view.contexts
            .get(planet)
            .ok_or_else(|| Failure::Refused("the planet is gone".to_string()))
    };
    match action {
        Action::Rest => {}
        Action::Build {
            planet_id,
            building,
        } => {
            let order = quotes::building_quote(&account, context(planet_id)?, *building)?;
            database.gameplay_enqueue_building(&order).await?;
        }
        Action::Research { technology, .. } => {
            let context = view
                .research
                .as_ref()
                .ok_or_else(|| Failure::Refused("there is no laboratory".to_string()))?;
            let order = quotes::research_quote(&account, context, *technology)?;
            database.gameplay_enqueue_research(&order).await?;
        }
        Action::Produce {
            planet_id,
            unit,
            quantity,
        } => {
            let order = quotes::unit_quote(&account, context(planet_id)?, *unit, *quantity)?;
            database.gameplay_enqueue_ships(&order).await?;
        }
        Action::Launch { .. } => {
            if let Some(input) = flight(turn, action) {
                database.launch_fleet(input).await?;
            }
        }
        Action::Offer {
            planet_id,
            gives,
            gives_amount,
            wants,
            wants_amount,
            ships,
        } => {
            let input = MarketListingInput {
                command_id: turn.command_id(),
                planet_id: *planet_id,
                offered_resource: GOODS[*gives].to_string(),
                offered_amount: *gives_amount,
                wanted_resource: GOODS[*wants].to_string(),
                wanted_amount: *wants_amount,
                ships: carriers(ships),
            };
            database.create_market_listing(turn.user_id, &input).await?;
        }
        Action::Reprice {
            listing_id,
            wanted_amount,
            ..
        } => {
            database
                .reprice_bot_market_listing(
                    turn.user_id,
                    *listing_id,
                    *wanted_amount,
                    &turn.command_id(),
                )
                .await?;
        }
        Action::Accept {
            planet_id,
            listing_id,
            ships,
        } => {
            let input = MarketAcceptInput {
                command_id: turn.command_id(),
                listing_id: *listing_id,
                planet_id: *planet_id,
                ships: carriers(ships),
            };
            database.accept_market_listing(turn.user_id, &input).await?;
        }
    }
    Ok(())
}

/// The order for a flight, or `None` for anything else.
fn flight(turn: &BotTurn, action: &Action) -> Option<FleetLaunchInput> {
    let Action::Launch {
        planet_id,
        mission,
        target_kind,
        target,
        ships,
        cargo,
        hold_seconds,
        ..
    } = action
    else {
        return None;
    };
    Some(FleetLaunchInput {
        user_id: turn.user_id.to_string(),
        universe_id: turn.universe_id,
        command_id: turn.command_id(),
        mission_type: mission.to_string(),
        source_kind: FleetSourceKind::Planet,
        origin_planet_id: planet_id.to_string(),
        origin_moon_id: None,
        target_kind: target_kind.to_string(),
        target_galaxy: target.galaxy,
        target_system: target.system,
        target_position: target.position,
        acs_group_id: None,
        ships: ships
            .iter()
            .map(|(unit, count)| (unit.key().to_string(), *count))
            .collect(),
        cargo_metal: cargo[0],
        cargo_crystal: cargo[1],
        cargo_deuterium: cargo[2],
        speed_percent: 100,
        hold_seconds: *hold_seconds,
    })
}

fn carriers(ships: &BTreeMap<Unit, i64>) -> CargoShips {
    let count = |unit| ships.get(&unit).copied().unwrap_or(0);
    CargoShips {
        small_cargo: count(Unit::SmallCargo),
        large_cargo: count(Unit::LargeCargo),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fault_is_told_from_a_refusal() {
        assert!(matches!(
            Failure::from(GameplayWriteError::InsufficientResources),
            Failure::Refused(_)
        ));
        assert!(matches!(
            Failure::from(GameplayWriteError::Database("gone".to_string())),
            Failure::Fault(_)
        ));
        assert!(matches!(
            Failure::from(FleetWriteError::RateLimited {
                retry_after_seconds: 5
            }),
            Failure::Refused(_)
        ));
        assert!(matches!(
            Failure::from(MarketError::Retryable("busy".to_string())),
            Failure::Fault(_)
        ));
    }

    #[test]
    fn units_that_were_not_seen_are_not_zero() {
        let row = EspionageReportRow {
            id: 1,
            created_at_unix: 100,
            target_username: "Someone".to_string(),
            target_kind: "planet".to_string(),
            galaxy: 1,
            system: 1,
            position: 4,
            detail_level: "fleet".to_string(),
            probes_sent: 1,
            resources: serde_json::json!({"metal": 7, "crystal": 8, "deuterium": 9}),
            ships: Some(serde_json::json!({"cruiser": 2, "bomber": 0})),
            defenses: None,
            buildings: None,
            research: None,
        };
        let report = read_report(&row, 160);
        assert_eq!(report.age_seconds, 60);
        assert_eq!(report.stock, [7, 8, 9]);
        assert_eq!(report.ships, Some([(Unit::Cruiser, 2)].into()));
        assert_eq!(report.defences, None);
    }
}
