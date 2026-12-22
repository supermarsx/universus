//! Every setting at its smallest and its largest value: the game goes on. Two
//! new players use everything that the settings touch, and all of it ends. Each
//! case has a database of its own.

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::http::StatusCode;
use platform_db::Database;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};
use tokio_postgres::Client;

struct Game {
    db: TestDatabase,
    database: Database,
    client: Client,
    app: axum::Router,
    admin: i32,
}

/// What was refused in one round, by the name of the action.
type Refused = Vec<(&'static str, StatusCode, String)>;

impl Game {
    async fn create() -> Self {
        let db = TestDatabase::create().await;
        let admin = sign_in(&db, "Balance", "superadmin").await.id;
        let client = db.client().await;
        // Within the smallest map, and away from the places used below.
        client
            .batch_execute("UPDATE planets SET galaxy = 1, system = 2, position = 1")
            .await
            .unwrap();
        Self {
            database: db.database(),
            client,
            app: router(&db),
            db,
            admin,
        }
    }

    async fn sql(&self, statements: &str) {
        self.client
            .batch_execute(statements)
            .await
            .unwrap_or_else(|error| panic!("{statements}: {error:?}"));
    }

    async fn id(&self, query: &str) -> i32 {
        self.client.query_one(query, &[]).await.unwrap().get(0)
    }

    async fn set(&self, key: &str, value: &str) {
        self.database
            .set_setting(key, value, self.admin, None)
            .await
            .unwrap_or_else(|error| panic!("{key} = {value}: {error}"));
    }

    /// A new player on a developed planet with a moon, and the planet's id.
    async fn player(&self, name: &str, position: i32) -> (Actor, i32, i32) {
        let actor = sign_in(&self.db, name, "player").await;
        let planet = self
            .id(&format!(
                "SELECT id FROM planets WHERE user_id = {}",
                actor.id
            ))
            .await;
        self.sql(&format!(
            "INSERT INTO research (user_id) VALUES ({id}) ON CONFLICT DO NOTHING;
             UPDATE research SET computer_technology = 50, astrophysics = 9, energy_technology = 12,
                 combustion_drive = 10, impulse_drive = 10, hyperspace_drive = 10,
                 espionage_technology = 8, graviton_technology = 1, hyperspace_technology = 8
             WHERE user_id = {id};
             UPDATE planets SET galaxy = 1, system = 1, position = {position},
                 metal = 2000000000, crystal = 2000000000, deuterium = 2000000000,
                 metal_storage = 30, crystal_storage = 30, deuterium_tank = 30,
                 robotics_factory = 10, shipyard = 12, research_lab = 12, missile_silo = 10,
                 small_cargo = 1000, large_cargo = 100000, light_fighter = 1000, recycler = 100000,
                 espionage_probe = 100, colony_ship = 5, deathstar = 20, cruiser = 100,
                 interplanetary_missile = 20, rocket_launcher = 50
             WHERE id = {planet};
             INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields,
                                metal, crystal, deuterium, lunar_base, sensor_phalanx, jump_gate,
                                cruiser)
             SELECT id, user_id, universe_id, 'Moon', 8000, 20, 90000000, 90000000, 2000000000,
                    3, 5, 1, 10
             FROM planets WHERE id = {planet};",
            id = actor.id,
        ))
        .await;
        let moon = self
            .id(&format!("SELECT id FROM moons WHERE planet_id = {planet}"))
            .await;
        (actor, planet, moon)
    }

    /// Everything that the settings touch, once.
    async fn play(&self, case: &str, makes_moon: bool) -> Refused {
        let (one, home, moon) = self.player("PlayerOne", 1).await;
        let (two, target, _) = self.player("PlayerTwo", 2).await;
        if makes_moon {
            self.sql(&format!("DELETE FROM moons WHERE planet_id = {target}"))
                .await;
        }
        let mut refused = Refused::new();
        let app = self.app.clone();
        let mut act = |name: &'static str, status: StatusCode, body: &Value| {
            assert!(
                !status.is_server_error(),
                "{case}: {name} answers {status} {body}"
            );
            if !status.is_success() {
                refused.push((name, status, body["error"].to_string()));
            }
        };
        macro_rules! ask {
            ($name:literal, $actor:expr, $method:literal, $path:expr, $body:expr) => {{
                let (status, body) = call(&app, $method, &$path, $actor, $body).await;
                act($name, status, &body);
                body
            }};
        }

        for (name, path) in [
            ("planets", "/api/planets".to_string()),
            ("balance", "/meta/balance".to_string()),
            ("galaxy", "/api/galaxy/1/1".to_string()),
            ("galaxies", "/api/galaxy".to_string()),
            ("resources", format!("/api/planets/{home}/resources")),
            ("buildings", format!("/api/planets/{home}/buildings")),
            ("units", format!("/api/shipyard/{home}/build-options")),
            ("research list", "/api/research".to_string()),
            ("moon buildings", format!("/api/moons/{moon}/buildings")),
            ("fleets", "/api/fleet".to_string()),
        ] {
            let (status, body) = call(&app, "GET", &path, &one, None).await;
            act(name, status, &body);
        }

        for (name, building) in [("mine", "metalMine"), ("solar plant", "solarPlant")] {
            let (status, body) = call(
                &app,
                "POST",
                &format!("/api/planets/{home}/build"),
                &one,
                Some(json!({ "buildingType": building })),
            )
            .await;
            act(name, status, &body);
        }
        ask!(
            "moon building",
            &one,
            "POST",
            format!("/api/moons/{moon}/build"),
            Some(json!({ "buildingType": "lunarBase" }))
        );
        ask!(
            "research",
            &one,
            "POST",
            "/api/research/start",
            Some(json!({ "technologyType": "energyTechnology", "planetId": home.to_string() }))
        );
        for (name, quantity) in [("one ship", 1), ("1,000 ships", 1_000)] {
            let (status, body) = call(
                &app,
                "POST",
                "/api/shipyard/build",
                &one,
                Some(json!({ "planetId": home, "shipType": "smallCargo", "quantity": quantity })),
            )
            .await;
            act(name, status, &body);
        }
        ask!(
            "message",
            &one,
            "POST",
            "/api/messages/send",
            Some(json!({ "commandId": "letter", "to": "PlayerTwo",
                          "subject": "Hello", "body": "Hello" }))
        );

        let founded = ask!(
            "alliance",
            &two,
            "POST",
            "/api/alliances",
            Some(json!({ "name": "Alliance", "tag": "AAA",
                          "planetId": target }))
        );
        if founded["success"] == true {
            ask!(
                "deposit",
                &two,
                "POST",
                "/api/alliance/treasury/deposit",
                Some(json!({ "commandId": "in", "planetId": target,
                              "metal": 1, "ships": { "large_cargo": 5000 } }))
            );
        }

        let flight = |command: &str,
                      mission: &str,
                      kind: &str,
                      position: i32,
                      ship: &str,
                      count: i64,
                      metal: i64| {
            json!({
                "commandId": command, "mission": mission,
                "originPlanetId": home.to_string(), "targetKind": kind, "targetGalaxy": 1,
                "targetSystem": 1, "targetPosition": position,
                "ships": [{ "shipType": ship, "count": count }],
                "cargo": { "metal": metal, "crystal": 0, "deuterium": 0 }
            })
        };
        self.sql(&format!(
            "INSERT INTO debris_fields (universe_id, galaxy, system, position, metal, crystal)
             SELECT universe_id, 1, 1, 2, 5000, 5000 FROM planets WHERE id = {target}
             ON CONFLICT DO NOTHING"
        ))
        .await;
        let positions = self
            .database
            .balance_settings()
            .await
            .unwrap()
            .fleet
            .max_positions;
        for (name, order) in [
            (
                "transport",
                flight("transport", "transport", "planet", 2, "largeCargo", 5, 100),
            ),
            (
                "espionage",
                flight(
                    "espionage",
                    "espionage",
                    "planet",
                    2,
                    "espionageProbe",
                    1,
                    0,
                ),
            ),
            (
                "attack",
                flight("attack", "attack", "planet", 2, "lightFighter", 900, 0),
            ),
            (
                "harvest",
                flight("harvest", "harvest", "debris", 2, "recycler", 2, 0),
            ),
            (
                "colonize",
                flight(
                    "colonize",
                    "colonize",
                    "empty_coordinate",
                    4,
                    "colonyShip",
                    1,
                    0,
                ),
            ),
            (
                "last place",
                flight(
                    "last",
                    "colonize",
                    "empty_coordinate",
                    positions,
                    "colonyShip",
                    1,
                    0,
                ),
            ),
            (
                "expedition",
                flight(
                    "expedition",
                    "expedition",
                    "expedition_slot",
                    positions + 1,
                    "largeCargo",
                    5,
                    0,
                ),
            ),
            (
                "destroy",
                flight("destroy", "destroy", "moon", 2, "deathstar", 5, 0),
            ),
        ] {
            if makes_moon && name == "destroy" {
                continue;
            }
            let (status, body) = call(&app, "POST", "/api/fleet/send", &one, Some(order)).await;
            act(name, status, &body);
        }
        ask!(
            "phalanx",
            &one,
            "POST",
            format!("/api/moons/{moon}/phalanx"),
            Some(json!({ "targetGalaxy": 1, "targetSystem": 1, "targetPosition": 2 }))
        );
        ask!(
            "missiles",
            &one,
            "POST",
            "/api/missiles/launch",
            Some(json!({ "commandId": "strike",
                          "originPlanetId": home.to_string(), "targetGalaxy": 1,
                          "targetSystem": 1, "targetPosition": 2, "missiles": 2 }))
        );
        let listing = ask!(
            "listing",
            &one,
            "POST",
            "/api/marketplace/listings",
            Some(json!({ "commandId": "offer", "planetId": home,
                          "offered": { "resource": "metal", "amount": 30000 },
                          "wanted": { "resource": "crystal", "amount": 20000 },
                          "ships": { "large_cargo": 500 } }))
        );
        if let Some(id) = listing["data"]["listing"]["id"].as_i64() {
            ask!(
                "trade",
                &two,
                "POST",
                format!("/api/marketplace/listings/{id}/accept"),
                Some(json!({ "commandId": "buy", "planetId": target,
                              "ships": { "large_cargo": 500 } }))
            );
        }
        self.finish(case).await;
        if makes_moon {
            let query = format!("SELECT COUNT(*)::INTEGER FROM moons WHERE planet_id = {target}");
            assert_eq!(self.id(&query).await, 1, "{case}: no moon was made");
        }
        for (name, path) in [
            ("planets", "/api/planets".to_string()),
            ("reports", "/api/reports/combat".to_string()),
            ("spy reports", "/api/reports/espionage".to_string()),
            ("missile reports", "/api/missiles/reports".to_string()),
            ("moons", "/api/moons".to_string()),
        ] {
            let (status, body) = call(&app, "GET", &path, &two, None).await;
            act(name, status, &body);
        }
        refused
    }

    /// The scheduler, until nothing is under way.
    async fn finish(&self, case: &str) {
        for pass in 0.. {
            self.sql(
                "UPDATE construction_queue SET start_time = start_time - INTERVAL '900 days',
                     end_time = LEAST(end_time, now()::TIMESTAMP) - INTERVAL '900 days'
                 WHERE completed_at IS NULL;
                 UPDATE research_queue SET start_time = start_time - INTERVAL '900 days',
                     end_time = LEAST(end_time, now()::TIMESTAMP) - INTERVAL '900 days'
                 WHERE completed_at IS NULL;
                 UPDATE shipyard_queue SET start_time = start_time - INTERVAL '900 days',
                     end_time = LEAST(end_time, now()::TIMESTAMP) - INTERVAL '900 days',
                     next_unit_at = LEAST(next_unit_at, now()::TIMESTAMP) - INTERVAL '900 days'
                 WHERE completed_at IS NULL;
                 UPDATE fleets SET phase_due_at = departed_at
                 WHERE status IN ('outbound', 'holding', 'returning');
                 UPDATE missile_attacks
                 SET arrives_at = launched_at + INTERVAL '1 second' - INTERVAL '9000 days',
                     launched_at = launched_at - INTERVAL '9000 days'
                 WHERE status = 'in_flight';",
            )
            .await;
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            let orders = self
                .database
                .process_due_gameplay_queues(500)
                .await
                .unwrap();
            assert_eq!(orders.failed, 0, "{case}: an order failed");
            let fleets = self
                .database
                .process_due_fleet_missions("bounds", 100, 30)
                .await
                .unwrap();
            assert_eq!(fleets.failed, 0, "{case}: {fleets:?}");
            let missiles = self
                .database
                .process_due_missile_attacks(100)
                .await
                .unwrap();
            assert_eq!(missiles.failed, 0, "{case}: {missiles:?}");
            self.database.end_due_market_listings().await.unwrap();
            let open: i64 = self
                .client
                .query_one(
                    "SELECT (SELECT COUNT(*) FROM fleets
                             WHERE status IN ('outbound', 'holding', 'returning'))
                          + (SELECT COUNT(*) FROM missile_attacks WHERE status = 'in_flight')
                          + (SELECT COUNT(*) FROM construction_queue WHERE completed_at IS NULL)
                          + (SELECT COUNT(*) FROM research_queue WHERE completed_at IS NULL)
                          + (SELECT COUNT(*) FROM shipyard_queue WHERE completed_at IS NULL)",
                    &[],
                )
                .await
                .unwrap()
                .get(0);
            if open == 0 {
                return;
            }
            assert!(pass < 12, "{case}: {open} things never end");
        }
    }
}

/// Refusals that are what the setting is for.
const MEANT: &[(&str, &str, &str)] = &[
    ("fleet.launches_per_hour = 1", "", "Too many requests"),
    ("limits.changes_per_minute = 10", "", "Too many requests"),
    (
        "buildings.max_queue_size = 1",
        "solar plant",
        "holds at most 1 orders",
    ),
    (
        "economy, all smallest",
        "solar plant",
        "holds at most 1 orders",
    ),
    (
        "alliance.treasury_daily_deposit = 0",
        "deposit",
        "Daily treasury limit",
    ),
    (
        "fleet.max_active_per_planet = 1",
        "",
        "no fleet slots are available",
    ),
    (
        "fleet.max_active_per_planet = 1",
        "trade",
        "No fleet slot is free",
    ),
    (
        "missiles.range_per_drive_level = 0",
        "missiles",
        "impulse drive is not developed",
    ),
    (
        "missiles.range_reduction = 499",
        "missiles",
        "impulse drive is not developed",
    ),
    (
        "ships.max_units_per_order = 1",
        "1,000 ships",
        "between 1 and 1",
    ),
    ("moon.fields_per_lunar_base = 1", "moon building", "fields"),
    (
        "moon.max_lunar_base = 1",
        "moon building",
        "at most level 1",
    ),
];

/// Settings that need another one changed first.
const FIRST: &[(&str, &str, &str)] = &[
    ("moon.max_diameter", "1", "moon.min_diameter"),
    ("moon.min_diameter", "100000", "moon.max_diameter"),
];

struct Case {
    name: String,
    settings: Vec<(String, String)>,
    /// The target has no moon, so that the battle can make one.
    makes_moon: bool,
}

async fn run(case: &Case) -> Refused {
    let game = Game::create().await;
    for (key, value) in &case.settings {
        game.set(key, value).await;
    }
    game.play(&case.name, case.makes_moon).await
}

fn pairs(values: &[(&str, &str)]) -> Vec<(String, String)> {
    values
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

/// Several settings at once, where their product or relation could matter.
fn combinations(settings: &[platform_db::SettingRow]) -> Vec<Case> {
    let mut cases = Vec::new();
    let all = |prefixes: &[&str], largest: bool| {
        settings
            .iter()
            .filter(|setting| {
                prefixes
                    .iter()
                    .any(|prefix| setting.key.starts_with(prefix))
            })
            .filter_map(|setting| {
                let bound = if largest {
                    &setting.max_value
                } else {
                    &setting.min_value
                };
                Some((setting.key.clone(), bound.clone()?))
            })
            .collect::<Vec<_>>()
    };
    let speeds = [
        "fleet.speed",
        "fleet.ship_speed",
        "fleet.fuel",
        "fleet.cargo",
        "fleet.min_destroy",
        "missiles.flight",
    ];
    let economy = ["resources.", "buildings.", "research."];
    let combat = [
        "combat.damage",
        "combat.armor",
        "combat.shield",
        "combat.max_b",
    ];
    for (name, prefixes) in [
        ("movement", &speeds[..]),
        ("economy", &economy[..]),
        ("combat", &combat[..]),
    ] {
        for (size, largest) in [("smallest", false), ("largest", true)] {
            cases.push(Case {
                name: format!("{name}, all {size}"),
                settings: all(prefixes, largest),
                makes_moon: false,
            });
        }
    }
    for (name, base, step, jitter, least, most) in [
        ("smallest moons", "1", "0", "0", "1", "1"),
        (
            "largest moons",
            "100000",
            "10000",
            "5000",
            "100000",
            "100000",
        ),
        ("small moons with jitter", "1", "0", "5000", "1", "100000"),
    ] {
        let most = ("moon.max_diameter", most);
        let least = ("moon.min_diameter", least);
        let (first, second) = if least.1 == "1" {
            (least, most)
        } else {
            (most, least)
        };
        cases.push(Case {
            name: name.to_string(),
            settings: pairs(&[
                ("combat.debris_field_percentage", "1"),
                ("moon.chance_unit", "1000"),
                ("moon.chance_cap_percent", "100"),
                ("moon.base_diameter", base),
                ("moon.diameter_per_percent", step),
                ("moon.diameter_jitter", jitter),
                first,
                second,
            ]),
            makes_moon: true,
        });
    }
    for outcome in ["nothing", "metal", "darkMatter", "shipLoss"] {
        let mut weights = json!({ "nothing": 0, "metal": 0, "darkMatter": 0, "shipLoss": 0 });
        weights[outcome] = json!(100);
        cases.push(Case {
            name: format!("expeditions bring only {outcome}"),
            settings: pairs(&[("fleet.expedition_outcomes", &weights.to_string())]),
            makes_moon: false,
        });
    }
    cases
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_game_goes_on_at_both_bounds_of_every_setting() {
    let settings = {
        let game = Game::create().await;
        game.database.settings(None).await.unwrap()
    };
    let mut cases = combinations(&settings);
    cases.push(Case {
        name: "defaults".to_string(),
        settings: Vec::new(),
        makes_moon: false,
    });
    for setting in &settings {
        let values = match setting.data_type.as_str() {
            "number" => vec![setting.min_value.clone(), setting.max_value.clone()],
            "boolean" => vec![Some("false".to_string()), Some("true".to_string())],
            // The table of expeditions, above.
            _ => continue,
        };
        for value in values {
            let value = value.unwrap_or_else(|| panic!("{} has no bound", setting.key));
            let mut changes = Vec::new();
            if let Some((_, _, other)) = FIRST
                .iter()
                .find(|(key, bound, _)| *key == setting.key && *bound == value)
            {
                changes.push((other.to_string(), value.clone()));
            }
            changes.push((setting.key.clone(), value.clone()));
            cases.push(Case {
                name: format!("{} = {value}", setting.key),
                settings: changes,
                makes_moon: false,
            });
        }
    }
    assert!(cases.len() > 130, "{}", cases.len());

    let mut cases = cases.into_iter();
    let mut running = tokio::task::JoinSet::new();
    let mut faults = Vec::new();
    loop {
        while running.len() < 6 {
            let Some(case) = cases.next() else { break };
            running.spawn(async move {
                let name = case.name.clone();
                let work = tokio::task::spawn_blocking(move || {
                    tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap()
                        .block_on(run(&case))
                });
                (name, work.await)
            });
        }
        let Some(finished) = running.join_next().await else {
            break;
        };
        match finished.unwrap() {
            (name, Ok(refused)) => {
                for (action, status, reason) in refused {
                    let meant = MEANT.iter().any(|(case, only, text)| {
                        *case == name && action.contains(only) && reason.contains(text)
                    });
                    if !meant {
                        faults.push(format!("{name}: {action} answers {status} {reason}"));
                    }
                }
            }
            (name, Err(error)) => faults.push(format!("{name}: {error}")),
        }
    }
    assert!(faults.is_empty(), "{faults:#?}");
}
