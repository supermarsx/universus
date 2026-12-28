//! A player gives up a colony, on the migrated schema (PLN-009).

mod fleet_support;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use fleet_support::{Player, World};
use game_economy::{Building, Unit};
use platform_db::{
    AbandonBlocker, AbandonError, AbandonPreview, AccountCreateInput, AllianceFoundInput,
    CargoShips, CombatReportRow, FleetLaunchInput, FleetSourceKind, GameplayQueueInput,
    MarketListingInput, TreasuryMove, TreasuryMoveInput,
};
use platform_testkit::TestDatabase;

type Place = (i32, i32, i32);

/// A player with a second planet next to the first. The first planet of the
/// others is close by.
struct Scene {
    world: World,
    colony: i32,
    place: Place,
}

impl Scene {
    /// The defender owns the colony.
    async fn create() -> Self {
        let mut world = World::create().await;
        world.move_next_to_attacker(1).await;
        let (galaxy, system, _) = world.attacker.coordinates;
        let place = (galaxy, system, 9);
        let colony = settle(&world, &world.defender, place).await;
        for planet in [world.attacker.planet_id, world.defender.planet_id, colony] {
            world.stock(planet, STOCK).await;
        }
        Self {
            world,
            colony,
            place,
        }
    }

    fn owner(&self) -> &Player {
        &self.world.defender
    }

    async fn preview(&self) -> AbandonPreview {
        self.world
            .database
            .preview_abandon_colony(&self.owner().id, &self.colony.to_string())
            .await
            .unwrap()
    }

    async fn abandon(&self) -> Result<AbandonPreview, AbandonError> {
        self.world
            .database
            .abandon_colony(&self.owner().id, &self.colony.to_string())
            .await
    }

    /// Refused for exactly one reason, and nothing has changed.
    async fn refused(&self) -> AbandonBlocker {
        let preview = self.preview().await;
        assert_eq!(preview.blockers.len(), 1, "{preview:?}");
        assert_eq!(
            self.abandon().await,
            Err(AbandonError::Blocked(preview.blockers.clone()))
        );
        assert_eq!(self.colonies().await, 1);
        assert_eq!(
            self.world
                .number("SELECT COUNT(*) FROM planet_abandonments")
                .await,
            0
        );
        preview.blockers[0].clone()
    }

    async fn colonies(&self) -> i64 {
        self.world
            .number(&format!(
                "SELECT COUNT(*) FROM planets WHERE id = {}",
                self.colony
            ))
            .await
    }

    /// From the attacker's first planet to the colony.
    fn raid(&self, command: &str, mission: &str, kind: &str, ship: &str) -> FleetLaunchInput {
        towards(
            self.world.mission(command, mission, kind, &[(ship, 1)]),
            self.place,
        )
    }

    /// From one planet of the owner to a place.
    fn own(&self, command: &str, from: i32, to: Place, mission: &str) -> FleetLaunchInput {
        let mut input = towards(
            self.world
                .mission(command, mission, "planet", &[("small_cargo", 1)]),
            to,
        );
        input.user_id = self.owner().id.clone();
        input.origin_planet_id = from.to_string();
        input
    }

    /// End the current phase of all fleets, `phases` times.
    async fn fly(&self, phases: usize) {
        for _ in 0..phases {
            self.world.make_due().await;
            let result = self.world.tick().await;
            assert_eq!(result.errors, Vec::<String>::new());
        }
    }
}

const STOCK: &str = "metal = 500000, crystal = 400000, deuterium = 300000,
    metal_mine = 0, crystal_mine = 0, deuterium_synthesizer = 0,
    small_cargo = 50, large_cargo = 100, cruiser = 200, deathstar = 5,
    espionage_probe = 50, recycler = 5, colony_ship = 5";

fn towards(mut input: FleetLaunchInput, place: Place) -> FleetLaunchInput {
    (
        input.target_galaxy,
        input.target_system,
        input.target_position,
    ) = place;
    input
}

async fn settle(world: &World, player: &Player, place: Place) -> i32 {
    world
        .client
        .query_one(
            "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             VALUES ($1, $2, 'Colony', $3, $4, $5) RETURNING id",
            &[
                &player.user_id,
                &world.universe_id,
                &place.0,
                &place.1,
                &place.2,
            ],
        )
        .await
        .unwrap()
        .get(0)
}

async fn moon_of(world: &World, planet: i32) -> i32 {
    world
        .client
        .query_one(
            "INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields)
             SELECT id, user_id, universe_id, 'Luna', 5000, 5 FROM planets WHERE id = $1
             RETURNING id",
            &[&planet],
        )
        .await
        .unwrap()
        .get(0)
}

fn building(player: &Player, planet: i32, building: Building, level: i32) -> GameplayQueueInput {
    let cost = building.cost(level).unwrap();
    GameplayQueueInput {
        user_id: player.id.clone(),
        planet_id: planet.to_string(),
        item_type: building.key().to_string(),
        target_level: Some(level),
        quantity: None,
        metal_cost: cost.metal,
        crystal_cost: cost.crystal,
        deuterium_cost: cost.deuterium,
        energy_required: 0,
        duration_seconds: 0,
    }
}

async fn finish_orders(world: &World) {
    let result = world
        .database
        .process_due_gameplay_queues(100)
        .await
        .unwrap();
    assert_eq!(result.failed, 0, "{result:?}");
}

async fn score(world: &World, player: &Player) -> [i64; 3] {
    let score = world
        .database
        .gameplay_score_for_user(&player.id)
        .await
        .unwrap()
        .unwrap();
    [score.total_score, score.economy_score, score.military_score]
}

fn count(entries: &[(&str, i64)]) -> BTreeMap<String, i64> {
    entries
        .iter()
        .map(|(key, count)| (key.to_string(), *count))
        .collect()
}

#[tokio::test]
async fn abandonment_counts_rebuilt_levels_only_once() {
    let scene = Scene::create().await;
    let (world, owner, colony) = (&scene.world, scene.owner(), scene.colony);
    let db = &world.database;
    db.gameplay_enqueue_building(&building(owner, owner.planet_id, Building::MetalStorage, 1))
        .await
        .unwrap();
    finish_orders(world).await;
    let home = score(world, owner).await[1];
    let order = building(owner, colony, Building::AllianceDepot, 1);
    db.gameplay_enqueue_building(&order).await.unwrap();
    finish_orders(world).await;
    assert!(score(world, owner).await[1] > home);
    db.gameplay_demolish_building(
        &owner.id,
        &colony.to_string(),
        None,
        "alliance_depot",
        1,
        "down",
    )
    .await
    .unwrap();
    assert!(
        matches!(db.gameplay_enqueue_building(&order).await, Err(platform_db::GameplayWriteError::Conflict(reason)) if reason=="demolition_busy")
    );
    world.client.batch_execute("UPDATE construction_queue SET start_time = now()-interval '1 hour', end_time = now() WHERE is_demolition").await.unwrap();
    finish_orders(world).await;
    assert_eq!(score(world, owner).await[1], home);
    let recount = db.recount_scores(Some(world.universe_id)).await.unwrap();
    assert!(
        !recount
            .differences
            .iter()
            .any(|entry| entry.user_id == owner.user_id && entry.category == "economy"),
        "{recount:?}"
    );
    db.gameplay_enqueue_building(&order).await.unwrap();
    finish_orders(world).await;
    scene.abandon().await.unwrap();
    assert_eq!(score(world, owner).await[1], home);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_colony_goes_with_its_moon_stock_orders_and_points() {
    let scene = Scene::create().await;
    let (world, owner, colony) = (&scene.world, scene.owner(), scene.colony);
    let moon = moon_of(world, colony).await;
    world
        .client
        .batch_execute(&format!(
            "UPDATE planets SET small_cargo = 0, large_cargo = 0, cruiser = 0, deathstar = 0,
                    espionage_probe = 0, recycler = 0, colony_ship = 0,
                    shipyard = 2, robotics_factory = 2 WHERE id = {colony};
             UPDATE moons SET metal = 1000000, crystal = 1000000, deuterium = 1000000
             WHERE id = {moon};
             INSERT INTO debris_fields (universe_id, galaxy, system, position, metal, crystal)
             VALUES ({}, {}, {}, {}, 700, 300);",
            world.universe_id, scene.place.0, scene.place.1, scene.place.2
        ))
        .await
        .unwrap();
    // Points from the home planet stay.
    world
        .database
        .gameplay_enqueue_building(&building(owner, owner.planet_id, Building::MetalStorage, 1))
        .await
        .unwrap();
    finish_orders(world).await;
    let home_score = score(world, owner).await;

    world
        .database
        .gameplay_enqueue_building(&building(owner, colony, Building::MetalStorage, 1))
        .await
        .unwrap();
    world
        .database
        .moon_enqueue_building(
            &moon.to_string(),
            &building(owner, colony, Building::LunarBase, 1),
        )
        .await
        .unwrap();
    let cost = Unit::RocketLauncher.spec().cost.times(10).unwrap();
    world
        .database
        .gameplay_enqueue_ships(&GameplayQueueInput {
            item_type: Unit::RocketLauncher.key().to_string(),
            target_level: None,
            quantity: Some(10),
            metal_cost: cost.metal,
            crystal_cost: cost.crystal,
            deuterium_cost: cost.deuterium,
            ..building(owner, colony, Building::MetalStorage, 1)
        })
        .await
        .unwrap();
    finish_orders(world).await;
    let full_score = score(world, owner).await;
    assert!(full_score[1] > home_score[1] && full_score[2] > home_score[2]);
    // One more order is under way.
    let mut open = building(owner, colony, Building::CrystalStorage, 1);
    open.duration_seconds = 5_000;
    world
        .database
        .gameplay_enqueue_building(&open)
        .await
        .unwrap();

    let preview = scene.preview().await;
    assert_eq!(preview.blockers, []);
    assert_eq!(preview.coordinates, scene.place);
    assert_eq!(preview.moon_name.as_deref(), Some("Luna"));
    let losses = &preview.losses;
    assert_eq!(losses.defences, count(&[("rocket_launcher", 10)]));
    assert_eq!(losses.ships, BTreeMap::new());
    assert_eq!(losses.buildings["metal_storage"], 1);
    assert_eq!(losses.moon_buildings["lunar_base"], 1);
    assert_eq!(losses.open_orders, 1);
    assert_eq!(losses.points, full_score[0] - home_score[0]);
    let stock = world
        .client
        .query_one(
            "SELECT (p.metal + m.metal)::BIGINT, (p.crystal + m.crystal)::BIGINT
             FROM planets p JOIN moons m ON m.planet_id = p.id WHERE p.id = $1",
            &[&colony],
        )
        .await
        .unwrap();
    let stock = (stock.get::<_, i64>(0), stock.get::<_, i64>(1));
    assert!(losses.metal >= stock.0 && losses.metal < stock.0 + 100);
    assert!(losses.crystal >= stock.1 && losses.crystal < stock.1 + 100);
    assert_eq!(score(world, owner).await, full_score, "only a preview");
    let home_before = world.holdings(owner).await.metal - stock.0;

    let done = scene.abandon().await.unwrap();
    assert_eq!(done.losses.points, preview.losses.points);
    assert_eq!(score(world, owner).await, home_score);
    assert_eq!(world.holdings(owner).await.metal, home_before, "no refund");
    for table in ["planets WHERE id", "moons WHERE planet_id"] {
        let left = format!("SELECT COUNT(*) FROM {table} = {colony}");
        assert_eq!(world.number(&left).await, 0, "{table}");
    }
    for queue in ["construction_queue", "shipyard_queue"] {
        let left =
            format!("SELECT COUNT(*) FROM {queue} WHERE planet_id = {colony} OR moon_id = {moon}");
        assert_eq!(world.number(&left).await, 0, "{queue}");
    }
    assert_eq!(
        world
            .number("SELECT metal + crystal FROM debris_fields")
            .await,
        1_000
    );
    let history = world
        .client
        .query_one("SELECT * FROM planet_abandonments", &[])
        .await
        .unwrap();
    assert_eq!(history.get::<_, i32>("planet_id"), colony);
    assert_eq!(history.get::<_, i32>("user_id"), owner.user_id);
    assert!(history.get::<_, bool>("had_moon"));
    assert_eq!(history.get::<_, i64>("points_lost"), losses.points);
    let lost = history.get::<_, serde_json::Value>("lost");
    assert_eq!(lost["defences"]["rocket_launcher"], 10);
    finish_orders(world).await;
    assert_eq!(scene.abandon().await, Err(AbandonError::NotFound));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_first_planet_and_foreign_planets_stay() {
    let scene = Scene::create().await;
    let (world, owner) = (&scene.world, scene.owner());
    let abandon = |user: String, planet: String| async move {
        world.database.abandon_colony(&user, &planet).await
    };
    let home = Err(AbandonError::Blocked(vec![AbandonBlocker::HomePlanet]));
    assert_eq!(
        abandon(owner.id.clone(), owner.planet_id.to_string()).await,
        home
    );
    // The last planet is also the first.
    assert_eq!(
        abandon(
            world.attacker.id.clone(),
            world.attacker.planet_id.to_string()
        )
        .await,
        home
    );
    for planet in [scene.colony.to_string(), "0".to_string(), "x".to_string()] {
        assert_eq!(
            abandon(world.attacker.id.clone(), planet).await,
            Err(AbandonError::NotFound)
        );
    }
    world
        .client
        .execute(
            "UPDATE users SET vacation_mode = TRUE, vacation_started_at = now() WHERE id = $1",
            &[&owner.user_id],
        )
        .await
        .unwrap();
    assert_eq!(scene.abandon().await, Err(AbandonError::Vacation));
    assert_eq!(scene.colonies().await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn own_fleets_to_or_from_the_colony_block_it() {
    let scene = Scene::create().await;
    let (world, owner) = (&scene.world, scene.owner());
    let moon = moon_of(world, scene.colony).await;
    world
        .client
        .execute(
            "UPDATE moons SET small_cargo = 5, deuterium = 100000 WHERE id = $1",
            &[&moon],
        )
        .await
        .unwrap();
    let home = owner.coordinates;
    let mut from_moon = scene.own("moon", scene.colony, home, "transport");
    from_moon.source_kind = FleetSourceKind::Moon;
    from_moon.origin_moon_id = Some(moon.to_string());
    let mut to_moon = scene.own("to-moon", owner.planet_id, scene.place, "transport");
    to_moon.target_kind = "moon".to_string();
    for input in [
        scene.own("away", scene.colony, home, "transport"),
        scene.own("in", owner.planet_id, scene.place, "deploy"),
        from_moon,
        to_moon,
    ] {
        let stays = input.mission_type == "deploy";
        let command = input.command_id.clone();
        let fleet = world.launch(input).await.unwrap();
        for status in ["outbound", "returning"] {
            let AbandonBlocker::FleetsInFlight(fleets) = scene.refused().await else {
                panic!("{command}");
            };
            assert_eq!(fleets.len(), 1, "{command}");
            assert_eq!(fleets[0].fleet_id, fleet.id);
            assert_eq!(fleets[0].status, status, "{command}");
            scene.fly(1).await;
            if stays {
                break;
            }
        }
        assert_eq!(scene.preview().await.blockers, [], "{command} is over");
    }
    // Fleets between other planets do not matter.
    let third = (home.0, home.1, 12);
    settle(world, owner, third).await;
    world
        .launch(scene.own("else", owner.planet_id, third, "transport"))
        .await
        .unwrap();
    scene.abandon().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn trades_treasury_fleets_and_research_block_it() {
    let scene = Scene::create().await;
    let (world, owner) = (&scene.world, scene.owner());
    let ships = CargoShips {
        small_cargo: 0,
        large_cargo: 5,
    };
    let listing = world
        .database
        .create_market_listing(
            owner.user_id,
            &MarketListingInput {
                command_id: "sell".to_string(),
                planet_id: scene.colony,
                offered_resource: "metal".to_string(),
                offered_amount: 30_000,
                wanted_resource: "crystal".to_string(),
                wanted_amount: 20_000,
                ships,
            },
        )
        .await
        .unwrap();
    assert_eq!(scene.refused().await, AbandonBlocker::OpenTrade);
    world
        .database
        .accept_market_listing(
            world.attacker.user_id,
            &platform_db::MarketAcceptInput {
                command_id: "buy".to_string(),
                listing_id: listing.id,
                planet_id: world.attacker.planet_id,
                ships,
            },
        )
        .await
        .unwrap();
    // The goods are under way, and the payment comes here.
    let blockers = scene.preview().await.blockers;
    assert!(
        matches!(
            &blockers[..],
            [AbandonBlocker::FleetsInFlight(fleets), AbandonBlocker::OpenTrade]
                if fleets[0].mission == "trade"
        ),
        "{blockers:?}"
    );
    scene.fly(2).await;
    assert_eq!(scene.preview().await.blockers, []);

    let alliance = AllianceFoundInput {
        name: "Settlers".to_string(),
        tag: "SET".to_string(),
        description: String::new(),
        planet_id: owner.planet_id,
    };
    world
        .database
        .found_alliance(owner.user_id, &alliance)
        .await
        .unwrap();
    world
        .database
        .move_alliance_treasury(
            owner.user_id,
            TreasuryMove::Deposit,
            &TreasuryMoveInput {
                command_id: "deposit".to_string(),
                planet_id: scene.colony,
                metal: 1_000,
                crystal: 0,
                deuterium: 0,
                ships,
            },
        )
        .await
        .unwrap();
    for _ in 0..2 {
        assert!(matches!(
            scene.refused().await,
            AbandonBlocker::FleetsInFlight(fleets) if fleets[0].mission == "treasury"
        ));
        scene.fly(1).await;
    }
    assert_eq!(scene.preview().await.blockers, []);

    // The laboratory of the colony helps research on the first planet.
    for (planet, linked) in [
        (scene.colony, vec![]),
        (owner.planet_id, vec![scene.colony]),
    ] {
        world
            .client
            .execute(
                "INSERT INTO research_queue (user_id, planet_id, research_type, level,
                                             metal_cost, crystal_cost, deuterium_cost,
                                             start_time, end_time, status, linked_planet_ids)
                 VALUES ($1, $2, 'energy_technology', 1, 0, 0, 0, now(),
                         now() + INTERVAL '1 hour', 'queued', $3)",
                &[&owner.user_id, &planet, &linked],
            )
            .await
            .unwrap();
        assert_eq!(scene.refused().await, AbandonBlocker::ResearchRunning);
        world
            .client
            .batch_execute("DELETE FROM research_queue")
            .await
            .unwrap();
    }
    scene.abandon().await.unwrap();
    // The history of the trade and the treasury is still there.
    let history = world
        .database
        .market_history(world.attacker.user_id, None, 10)
        .await
        .unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].status, "completed");
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM alliance_treasury_entries")
            .await,
        1
    );
}

/// Coordinates and status of all fleets, in order of launch.
async fn fleet_history(world: &World) -> Vec<serde_json::Value> {
    world
        .client
        .query(
            "SELECT to_jsonb(f) - ARRAY['origin_planet_id', 'origin_moon_id', 'target_planet_id',
                                        'target_moon_id', 'target_abandoned', 'updated_at'] AS f
             FROM fleets f ORDER BY id",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get("f"))
        .collect()
}

async fn battles(world: &World, player: &Player) -> Vec<CombatReportRow> {
    let list = world
        .database
        .combat_reports_for_user(&player.id, world.universe_id, None, 50)
        .await
        .unwrap();
    let mut reports = Vec::new();
    for report in list {
        reports.push(
            world
                .database
                .combat_report_for_user(&player.id, world.universe_id, &report.id.to_string())
                .await
                .unwrap()
                .unwrap(),
        );
    }
    reports
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn finished_fleets_and_reports_of_all_players_stay_readable() {
    let scene = Scene::create().await;
    let (world, owner) = (&scene.world, scene.owner());
    let moon = moon_of(world, scene.colony).await;
    world
        .client
        .execute(
            "UPDATE moons SET small_cargo = 5, deuterium = 100000 WHERE id = $1",
            &[&moon],
        )
        .await
        .unwrap();
    for (command, mission, kind, ship) in [
        ("raid", "attack", "planet", "cruiser"),
        ("raid-moon", "attack", "moon", "cruiser"),
        ("spy", "espionage", "planet", "espionage_probe"),
        ("gift", "transport", "planet", "small_cargo"),
    ] {
        world
            .launch(scene.raid(command, mission, kind, ship))
            .await
            .unwrap();
    }
    // Both ends at the same place, in both directions: the fleet refers to the
    // planet and the moon several times.
    let mut up = scene.own("up", scene.colony, scene.place, "deploy");
    up.target_kind = "moon".to_string();
    let mut down = scene.own("down", scene.colony, scene.place, "deploy");
    down.source_kind = FleetSourceKind::Moon;
    down.origin_moon_id = Some(moon.to_string());
    for input in [
        up,
        down,
        scene.own("home", scene.colony, owner.coordinates, "transport"),
    ] {
        world.launch(input).await.unwrap();
    }
    scene.fly(2).await;
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM fleets WHERE status NOT IN ('completed', 'destroyed')")
            .await,
        0
    );
    let fleets = fleet_history(world).await;
    assert_eq!(fleets.len(), 7);
    let attacker = &world.attacker;
    let seen = |player: String| async move {
        let mut fleets = world
            .database
            .fleet_missions_for_user(&player, world.universe_id)
            .await
            .unwrap();
        fleets.extend(
            world
                .database
                .past_fleet_missions_for_user(&player, world.universe_id, None, 100)
                .await
                .unwrap(),
        );
        fleets
    };
    let raids = battles(world, attacker).await;
    let defended = battles(world, owner).await;
    assert_eq!((raids.len(), defended.len()), (2, 2));
    let spied = world
        .database
        .espionage_reports_for_user(&attacker.id, world.universe_id, None, 10)
        .await
        .unwrap();
    assert_eq!(spied.len(), 1);
    let shown = seen(attacker.id.clone()).await.len();

    scene.abandon().await.unwrap();

    assert_eq!(fleet_history(world).await, fleets);
    assert_eq!(battles(world, attacker).await, raids);
    assert_eq!(battles(world, owner).await, defended);
    assert_eq!(
        world
            .database
            .espionage_reports_for_user(&attacker.id, world.universe_id, None, 10)
            .await
            .unwrap(),
        spied
    );
    assert_eq!(seen(attacker.id.clone()).await.len(), shown);
    seen(owner.id.clone()).await;
    // Whoever takes the place next has nothing to do with the old battles.
    settle(world, &world.outsider, scene.place).await;
    assert_eq!(battles(world, &world.outsider).await, []);
    assert_eq!(battles(world, attacker).await, raids);
}

/// Fleets of others neither block the owner nor lose anything, also when the
/// place has been settled again before they arrive.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn foreign_fleets_under_way_return_with_all_they_carry() {
    for settled_again in [false, true] {
        let scene = Scene::create().await;
        let world = &scene.world;
        moon_of(world, scene.colony).await;
        let before = world.holdings(&world.attacker).await;
        let mut fuel = 0;
        let mut ids = Vec::new();
        for (command, mission, kind, ship) in [
            ("raid", "attack", "planet", "cruiser"),
            ("raid-moon", "attack", "moon", "cruiser"),
            ("break", "destroy", "moon", "deathstar"),
            ("spy", "espionage", "planet", "espionage_probe"),
            ("gift", "transport", "planet", "small_cargo"),
        ] {
            let mut input = scene.raid(command, mission, kind, ship);
            if mission == "transport" {
                input.cargo_metal = 1_234;
            }
            let fleet = world.launch(input).await.unwrap();
            fuel += fleet.fuel_consumed;
            ids.push(fleet.id);
        }
        assert_eq!(scene.preview().await.blockers, []);
        scene.abandon().await.unwrap();
        let next = if settled_again {
            let planet = settle(world, &world.outsider, scene.place).await;
            moon_of(world, planet).await;
            Some(planet)
        } else {
            None
        };
        scene.fly(1).await;
        for id in &ids {
            let fleet = world.fleet(id).await;
            assert_eq!(fleet.status, "returning", "{fleet:?}");
        }
        scene.fly(1).await;
        let mut expected = before;
        expected.deuterium -= fuel;
        assert_eq!(world.holdings(&world.attacker).await, expected);
        for table in ["combat_reports", "espionage_reports"] {
            let made = format!("SELECT COUNT(*) FROM {table}");
            assert_eq!(world.number(&made).await, 0, "{table}");
        }
        if let Some(planet) = next {
            let metal = format!("SELECT metal::BIGINT FROM planets WHERE id = {planet}");
            assert!(
                world.number(&metal).await < 1_234,
                "the gift was not theirs"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_place_and_the_colony_slot_are_free_again() {
    let scene = Scene::create().await;
    let (world, owner) = (&scene.world, scene.owner());
    // Room for one colony.
    world.research(owner, "astrophysics = 1").await;
    let mut colonise = scene.own("full", owner.planet_id, scene.place, "colonize");
    colonise.target_kind = "empty_coordinate".to_string();
    colonise.ships = count(&[("colony_ship", 1)]);
    colonise.target_position = 13;
    let refused = world.launch(colonise.clone()).await.unwrap_err();
    assert!(refused.contains("another colony"), "{refused}");
    scene.abandon().await.unwrap();
    colonise.command_id = "again".to_string();
    colonise.target_position = scene.place.2;
    world.launch(colonise).await.unwrap();
    scene.fly(1).await;
    let settled = world
        .client
        .query_one(
            "SELECT id, user_id FROM planets
             WHERE galaxy = $1 AND system = $2 AND position = $3",
            &[&scene.place.0, &scene.place.1, &scene.place.2],
        )
        .await
        .unwrap();
    assert_eq!(settled.get::<_, i32>("user_id"), owner.user_id);
    assert!(settled.get::<_, i32>("id") > scene.colony);
}

/// Whatever comes first, each request sees all of the other or nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn simultaneous_requests_neither_strand_nor_lose_anything() {
    let scene = Scene::create().await;
    let (world, owner) = (&scene.world, scene.owner());
    world.research(&world.attacker, "astrophysics = 60").await;
    world.research(owner, "astrophysics = 60").await;
    for limit in ["minute", "target"] {
        let key = format!("fleet.espionage_launches_per_{limit}");
        world.setting(&key, "1000").await;
    }
    let (galaxy, system, position) = scene.place;
    let mut gone = 0;
    for round in 0..12 {
        let place = (galaxy, system + 1 + round, position);
        let colony = settle(world, owner, place).await;
        world.stock(colony, STOCK).await;
        let name = |what: &str| format!("{what}-{round}");
        // A raid and a colony ship arrive while the others act.
        for (command, mission, kind, ship) in [
            ("due", "attack", "planet", "cruiser"),
            ("spy", "espionage", "planet", "espionage_probe"),
        ] {
            let input = world.mission(&name(command), mission, kind, &[(ship, 1)]);
            world.launch(towards(input, place)).await.unwrap();
        }
        world.make_due().await;
        let away = towards(
            scene.own(&name("away"), colony, owner.coordinates, "transport"),
            owner.coordinates,
        );
        let late = towards(
            world.mission(&name("late"), "attack", "planet", &[("cruiser", 1)]),
            place,
        );
        let sale = MarketListingInput {
            command_id: name("sale"),
            planet_id: colony,
            offered_resource: "metal".to_string(),
            offered_amount: 3_000,
            wanted_resource: "crystal".to_string(),
            wanted_amount: 2_000,
            ships: CargoShips {
                small_cargo: 0,
                large_cargo: 1,
            },
        };
        let planet = colony.to_string();
        let (one, two, own, raid, listed, tick) = tokio::join!(
            world.database.abandon_colony(&owner.id, &planet),
            world.database.abandon_colony(&owner.id, &planet),
            async {
                if round % 3 == 0 {
                    world.launch(away).await.map(|_| ())
                } else {
                    Err("not tried".to_string())
                }
            },
            world.launch(late),
            async {
                if round % 3 == 1 {
                    world
                        .database
                        .create_market_listing(owner.user_id, &sale)
                        .await
                        .map(|_| ())
                        .map_err(|error| format!("{error:?}"))
                } else {
                    Err("not tried".to_string())
                }
            },
            world.tick(),
        );
        assert_eq!(tick.errors, Vec::<String>::new());
        assert!(one.is_err() || two.is_err(), "only one can succeed");
        let left = world
            .number(&format!("SELECT COUNT(*) FROM planets WHERE id = {colony}"))
            .await;
        if one.is_ok() || two.is_ok() {
            gone += 1;
            assert_eq!(left, 0);
            assert!(own.is_err() && listed.is_err(), "{own:?} {listed:?}");
        } else {
            assert_eq!(left, 1);
            assert!(own.is_ok() || listed.is_ok(), "{one:?} {two:?}");
        }
        for refused in [one, two] {
            assert!(
                matches!(
                    refused,
                    Ok(_) | Err(AbandonError::NotFound | AbandonError::Blocked(_))
                ),
                "{refused:?}"
            );
        }
        if let Err(error) = raid {
            assert!(!error.contains("Database"), "{error}");
        }
    }
    assert!(gone >= 4, "the rounds without own traffic must succeed");
    // Everyone comes home, and no reference is left hanging.
    scene.fly(3).await;
    assert_eq!(
        world
            .number(
                "SELECT COUNT(*) FROM fleets
                 WHERE status NOT IN ('completed', 'destroyed')
                    OR (target_kind IN ('planet', 'moon')
                        AND (target_planet_id IS NULL) <> target_abandoned)"
            )
            .await,
        0
    );
}

/// A place is given up while others are about to settle on it.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_place_has_one_planet_whoever_comes_first() {
    let scene = Scene::create().await;
    let world = &scene.world;
    for player in [&world.attacker, &world.outsider] {
        world.research(player, "astrophysics = 9").await;
        world
            .stock(player.planet_id, "colony_ship = 5, deuterium = 10000000")
            .await;
    }
    let mut free = scene.place;
    free.2 = 14;
    for player in [&world.attacker, &world.outsider] {
        let mut input = towards(
            world.mission(
                &format!("settle-{}", player.id),
                "colonize",
                "empty_coordinate",
                &[("colony_ship", 1)],
            ),
            free,
        );
        input.user_id = player.id.clone();
        input.origin_planet_id = player.planet_id.to_string();
        world.launch(input).await.unwrap();
    }
    // The owner settled there first, and leaves as the others arrive.
    let colony = settle(world, scene.owner(), free).await;
    world.make_due().await;
    let planet = colony.to_string();
    let (left, one, two) = tokio::join!(
        world.database.abandon_colony(&scene.owner().id, &planet),
        world.tick(),
        world.tick()
    );
    left.unwrap();
    assert_eq!((one.failed, two.failed), (0, 0), "{one:?} {two:?}");
    let there = format!(
        "SELECT COUNT(*) FROM planets WHERE galaxy = {} AND system = {} AND position = 14",
        free.0, free.1
    );
    assert!(world.number(&there).await <= 1);
    scene.fly(1).await;
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM fleets WHERE status <> 'completed'")
            .await,
        0
    );
}

/// The database itself keeps history from being rewritten.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn references_are_cleared_only_for_an_abandoned_planet() {
    let scene = Scene::create().await;
    let world = &scene.world;
    world
        .launch(scene.raid("raid", "attack", "planet", "cruiser"))
        .await
        .unwrap();
    for change in [
        "target_planet_id = NULL, target_abandoned = TRUE",
        "target_abandoned = TRUE",
        "origin_planet_id = NULL",
        "origin_planet_id = target_planet_id",
    ] {
        let refused = world
            .client
            .batch_execute(&format!("UPDATE fleets SET {change}"))
            .await;
        assert!(refused.is_err(), "{change}");
    }
    scene.fly(2).await;
    let refused = world
        .client
        .batch_execute(&format!("DELETE FROM planets WHERE id = {}", scene.colony))
        .await;
    assert!(refused.is_err(), "the reports still refer to it");
}

/// A database with fleets, reports and a moon gets the new steps.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_existing_database_keeps_its_history() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(219).await;
    let database = db.database();
    let client = db.client().await;
    // Step 222 was released before 220 and 221. Registering reads the settings
    // of step 224, which adds rows only, and a launch calls the functions of 255
    // and 283. An arrival calls those of 294, which look at the missiles of 223.
    // Registration and fleet orders read the universe's settings from step 326,
    // including the demolition switch added in step 331.
    for step in [
        "222_production_history_and_payment_at_start.sql",
        "223_missile_attacks.sql",
        "224_missile_settings.sql",
        "255_seconds_left.sql",
        "283_exact_moments_and_outcomes.sql",
        "294_order_at_one_place.sql",
        "326_universe_game_settings.sql",
        "331_building_demolition.sql",
        "332_queued_demolition.sql",
        "333_production_percentages.sql",
        "335_vacation_attack_delay.sql",
        "336_specialist_ships.sql",
        "340_acs_settings.sql",
        "347_universe_access.sql",
        "349_account_age.sql",
    ] {
        let path = format!(
            "{}/../../database/sql/steps/{step}",
            env!("CARGO_MANIFEST_DIR")
        );
        client
            .batch_execute(&std::fs::read_to_string(path).unwrap())
            .await
            .unwrap();
    }
    // Reading a planet asks for these of steps 227 and 251 and a notice for that
    // of 266, which has no sentence since 293. The steps add what is missing.
    client
        .batch_execute(
            "ALTER TABLE planets ADD COLUMN merge_id BIGINT;
             ALTER TABLE notification_types
                 ADD COLUMN email_allowed BOOLEAN NOT NULL DEFAULT TRUE;
             ALTER TABLE notifications ALTER COLUMN title DROP NOT NULL,
                 ALTER COLUMN message DROP NOT NULL,
                 ADD COLUMN delivery_only BOOLEAN NOT NULL DEFAULT FALSE;
             ALTER TABLE universe_merges ADD COLUMN switched_at TIMESTAMPTZ,
                 ADD COLUMN source_speed INTEGER, ADD COLUMN target_speed INTEGER;
             ALTER TABLE universes ADD COLUMN landing_until TIMESTAMPTZ,
                 ADD COLUMN landing_notice JSONB;",
        )
        .await
        .unwrap();
    let mut players = Vec::new();
    for name in ["Raider", "Settler"] {
        let account = database
            .register_account_with_starting_state(AccountCreateInput {
                username: name.to_string(),
                email: format!("{name}@example.test"),
                password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
            })
            .await
            .unwrap();
        players.push(account.id.parse::<i32>().unwrap());
    }
    let (raider, settler) = (players[0], players[1]);
    client
        .batch_execute(&format!(
            "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             SELECT id, universe_id, 'Colony', 6, 66, 6 FROM users WHERE id = {settler};
             INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields)
             SELECT id, user_id, universe_id, 'Luna', 5000, 1 FROM planets WHERE position = 6
                AND system = 66;
             INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE research SET computer_technology = 50;
             UPDATE config_parameters SET current_value = 'false'
             WHERE parameter_key = 'combat.noob_protection_enabled';
             UPDATE planets SET cruiser = 10, espionage_probe = 10, small_cargo = 10,
                    deuterium = 10000000;"
        ))
        .await
        .unwrap();
    let planet = |user: i32, order: &'static str| {
        let client = &client;
        async move {
            client
                .query_one(
                    &format!(
                        "SELECT id, universe_id FROM planets WHERE user_id = $1
                         ORDER BY id {order} LIMIT 1"
                    ),
                    &[&user],
                )
                .await
                .unwrap()
        }
    };
    let base = planet(raider, "ASC").await;
    let colony = planet(settler, "DESC").await.get::<_, i32>("id");
    let universe_id = base.get::<_, i64>("universe_id");
    let mission = |command: &str, user: i32, from: i32, mission: &str, kind: &str, ship: &str| {
        FleetLaunchInput {
            user_id: user.to_string(),
            universe_id,
            command_id: command.to_string(),
            mission_type: mission.to_string(),
            source_kind: FleetSourceKind::Planet,
            origin_planet_id: from.to_string(),
            origin_moon_id: None,
            target_kind: kind.to_string(),
            target_galaxy: 6,
            target_system: 66,
            target_position: 6,
            acs_group_id: None,
            ships: count(&[(ship, 1)]),
            cargo_metal: 0,
            cargo_crystal: 0,
            cargo_deuterium: 0,
            speed_percent: 100,
            hold_seconds: 0,
        }
    };
    let from = base.get::<_, i32>("id");
    for input in [
        mission("raid", raider, from, "attack", "planet", "cruiser"),
        mission("raid-moon", raider, from, "attack", "moon", "cruiser"),
        mission(
            "spy",
            raider,
            from,
            "espionage",
            "planet",
            "espionage_probe",
        ),
        mission("up", settler, colony, "deploy", "moon", "small_cargo"),
    ] {
        database.launch_fleet(input).await.unwrap();
    }
    let fly = || async {
        client
            .batch_execute(
                "UPDATE fleets SET phase_due_at = departed_at
                 WHERE status IN ('outbound', 'returning')",
            )
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        let result = database
            .process_due_fleet_missions("upgrade", 100, 30)
            .await
            .unwrap();
        assert_eq!(result.errors, Vec::<String>::new());
    };
    fly().await;
    fly().await;
    // One more is on its way during the upgrade.
    database
        .launch_fleet(mission("late", raider, from, "attack", "planet", "cruiser"))
        .await
        .unwrap();
    let snapshot = || async {
        client
            .query_one(
                "SELECT (SELECT jsonb_agg(to_jsonb(f) - 'target_abandoned' ORDER BY id)
                         FROM fleets f)
                     || (SELECT jsonb_agg(to_jsonb(r) - 'target_abandoned' ORDER BY id)
                         FROM combat_reports r)
                     || (SELECT jsonb_agg(to_jsonb(e) ORDER BY id) FROM espionage_reports e)",
                &[],
            )
            .await
            .unwrap()
            .get::<_, serde_json::Value>(0)
    };
    let before = snapshot().await;
    assert!(before.as_array().unwrap().len() >= 7);
    db.migrate().await;
    // Cached plans of the old table shape.
    let client = db.client().await;
    let after = client
        .query_one(
            "SELECT (SELECT jsonb_agg(to_jsonb(f) - 'target_abandoned' ORDER BY id) FROM fleets f)
                 || (SELECT jsonb_agg(to_jsonb(r) - 'target_abandoned' ORDER BY id)
                     FROM combat_reports r)
                 || (SELECT jsonb_agg(to_jsonb(e) ORDER BY id) FROM espionage_reports e)",
            &[],
        )
        .await
        .unwrap()
        .get::<_, serde_json::Value>(0);
    assert_eq!(after, before);
    let database = db.database();
    let reports = database
        .combat_reports_for_user(&raider.to_string(), universe_id, None, 10)
        .await
        .unwrap();
    database
        .abandon_colony(&settler.to_string(), &colony.to_string())
        .await
        .unwrap();
    assert_eq!(
        database
            .combat_reports_for_user(&raider.to_string(), universe_id, None, 10)
            .await
            .unwrap(),
        reports
    );
    assert_eq!(reports.len(), 2);
}

/// The list of planets is read before their rows are locked, so a read can wait
/// for a planet that is gone when the wait ends. It then answers without it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reads_of_the_account_go_on_while_a_colony_is_given_up() {
    const COLONIES: usize = 100;
    const READERS: usize = 4;
    let mut scene = Scene::create().await;
    let home = scene.owner().planet_id;
    let (mut reads, mut failures) = (0, Vec::new());
    for _ in 0..COLONIES {
        let owner = scene.owner().id.clone();
        let done = Arc::new(AtomicBool::new(false));
        let readers = (0..READERS)
            .map(|reader| {
                let (database, owner) = (scene.world.database.clone(), owner.clone());
                let done = done.clone();
                tokio::spawn(async move {
                    let (mut reads, mut failures) = (0, Vec::new());
                    while !done.load(Ordering::Relaxed) {
                        let failure = if reader % 2 == 0 {
                            match database.gameplay_planets_for_user(&owner).await {
                                Ok(planets) => {
                                    assert!(planets.iter().any(|p| p.id == home.to_string()));
                                    None
                                }
                                Err(error) => Some(format!("planets: {error}")),
                            }
                        } else {
                            database
                                .gameplay_account_resources(&owner)
                                .await
                                .err()
                                .map(|error| format!("resources: {error}"))
                        };
                        reads += 1;
                        failures.extend(failure);
                    }
                    (reads, failures)
                })
            })
            .collect::<Vec<_>>();
        let given_up = scene.abandon().await;
        done.store(true, Ordering::Relaxed);
        for reader in readers {
            let (count, failed) = reader.await.unwrap();
            reads += count;
            failures.extend(failed);
        }
        given_up.unwrap();
        scene.colony = settle(&scene.world, scene.owner(), scene.place).await;
    }
    println!(
        "{reads} reads during {COLONIES} abandonments, {} failed",
        failures.len()
    );
    assert_eq!(failures, Vec::<String>::new());
}
