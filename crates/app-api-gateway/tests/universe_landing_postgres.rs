//! A merge of two universes in play, from the announcement on (UNI-008 to
//! UNI-010): nothing new starts, everything under way ends, nothing is lost.

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::http::StatusCode;
use platform_db::Database;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};
use tokio_postgres::Client;

struct World {
    database: Database,
    client: Client,
    app: axum::Router,
    owner: Actor,
    /// The universe that will be dissolved. The other one is 1.
    source: i64,
    /// Of the source: a leader with an ally. Their target at 3 has a moon.
    leader: Actor,
    ally: Actor,
    /// Of the receiving universe.
    dora: Actor,
    emil: Actor,
    _db: TestDatabase,
}

impl World {
    async fn create() -> Self {
        let db = TestDatabase::create().await;
        let (app, client) = (router(&db), db.client().await);
        // 40 launches at once are a race here, not a flood. Set before the first
        // request, because the gateway keeps what it has read for a while.
        client
            .batch_execute(
                "UPDATE config_parameters SET current_value = '1000'
                 WHERE parameter_key = 'fleet.launches_per_hour'",
            )
            .await
            .unwrap();
        let owner = sign_in(&db, "Owner", "superadmin").await;
        let dora = sign_in(&db, "Dora", "player").await;
        let emil = sign_in(&db, "Emil", "player").await;
        let staff = |method: &'static str, path: String, body: Value| {
            let (app, owner) = (&app, &owner);
            async move {
                let uri = format!("/api/universe/{path}");
                let (status, answer) = call(app, method, &uri, owner, Some(body)).await;
                assert_eq!(status, StatusCode::OK, "{uri}: {answer}");
                answer
            }
        };
        let made = staff("POST", "create".into(), json!({"name": "Vega"})).await;
        let source = made["data"]["universe"]["id"].as_i64().unwrap();
        // Going online needs a role that the test matrix covers.
        staff(
            "PATCH",
            format!("{source}/lifecycle"),
            json!({"state": "online"}),
        )
        .await;
        staff("PATCH", "1/registration".into(), json!({"open": false})).await;
        let leader = sign_in(&db, "Leader", "player").await;
        let ally = sign_in(&db, "Ally", "player").await;
        let target = sign_in(&db, "Target", "player").await;
        staff("PATCH", "1/registration".into(), json!({"open": true})).await;
        client
            .batch_execute(&format!(
                "INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
                 UPDATE research SET computer_technology = 50, astrophysics = 9,
                     combustion_drive = 10, impulse_drive = 10, hyperspace_drive = 10,
                     espionage_technology = 8;
                 UPDATE config_parameters SET current_value = 'false'
                 WHERE parameter_key = 'combat.noob_protection_enabled';
                 UPDATE config_parameters SET current_value = '50'
                 WHERE parameter_key = 'fleet.max_active_per_planet';
                 -- Every player on the place of their number, with no production.
                 UPDATE planets SET galaxy = 1, system = 1, position = place.number,
                     metal = 2000000, crystal = 2000000, deuterium = 2000000,
                     small_cargo = 100, large_cargo = 5000, light_fighter = 500, recycler = 10,
                     espionage_probe = 10, colony_ship = 5, deathstar = 5,
                     interplanetary_missile = 10, missile_silo = 5, alliance_depot = 1,
                     last_resource_update = clock_timestamp() + INTERVAL '30 days'
                 FROM (SELECT id, ROW_NUMBER() OVER (PARTITION BY universe_id ORDER BY id)::INTEGER
                              AS number FROM planets) AS place
                 WHERE place.id = planets.id;
                 INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields)
                 SELECT id, user_id, universe_id, 'Moon', 8000, 20 FROM planets
                 WHERE user_id = {target};
                 INSERT INTO debris_fields (universe_id, galaxy, system, position, metal, crystal)
                 VALUES ({source}, 1, 1, 3, 5000, 5000);
                 INSERT INTO alliances (id, name, tag, founder_id)
                 VALUES (1, 'Raiders', 'RAID', {leader});
                 INSERT INTO alliance_members (alliance_id, user_id)
                 VALUES (1, {leader}), (1, {ally}) ON CONFLICT DO NOTHING;
                 UPDATE users SET alliance_id = 1 WHERE id IN ({leader}, {ally});",
                target = target.id,
                leader = leader.id,
                ally = ally.id,
            ))
            .await
            .unwrap();
        Self {
            database: db.database(),
            client,
            app,
            owner,
            source,
            leader,
            ally,
            dora,
            emil,
            _db: db,
        }
    }

    async fn sql(&self, statements: &str) {
        self.client.batch_execute(statements).await.unwrap();
    }

    async fn number(&self, query: &str) -> i64 {
        self.client.query_one(query, &[]).await.unwrap().get(0)
    }

    async fn planet(&self, player: &Actor) -> i32 {
        self.client
            .query_one(
                "SELECT id FROM planets WHERE user_id = $1 ORDER BY id LIMIT 1",
                &[&player.id],
            )
            .await
            .unwrap()
            .get(0)
    }

    async fn post(&self, player: &Actor, path: &str, body: Value) -> (StatusCode, Value) {
        call(&self.app, "POST", path, player, Some(body)).await
    }

    async fn act(&self, player: &Actor, path: &str, body: Value) -> Value {
        let (status, answer) = self.post(player, path, body).await;
        assert!(status.is_success(), "{path}: {status} {answer}");
        answer
    }

    async fn merge(&self, method: &str, more: &str, body: Option<Value>) -> (StatusCode, Value) {
        let uri = format!("/api/universe/{}/merge{more}", self.source);
        call(&self.app, method, &uri, &self.owner, body).await
    }

    async fn announce(&self, automatically: bool) -> Value {
        let order = json!({"targetUniverseId": 1, "dryRun": false, "landingHours": 2,
                           "startAutomatically": automatically});
        let (status, body) = self.merge("POST", "/announcement", Some(order)).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        assert_eq!(body["data"]["progress"]["phase"], "announced");
        body
    }

    async fn progress(&self) -> Value {
        let (status, body) = self.merge("GET", "", None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["data"]["progress"].clone()
    }

    async fn flight(
        &self,
        player: &Actor,
        mission: &str,
        target: (&str, i32),
        ship: (&str, i64),
        metal: i64,
    ) -> Value {
        json!({
            "commandId": format!("{mission}-{}-{}", target.1, player.id), "mission": mission,
            "originPlanetId": self.planet(player).await.to_string(),
            "targetKind": target.0, "targetGalaxy": 1, "targetSystem": 1,
            "targetPosition": target.1,
            "ships": [{"shipType": ship.0, "count": ship.1}],
            "cargo": {"metal": metal, "crystal": 0, "deuterium": 0},
            "holdSeconds": if mission == "acs_defend" { 7_200 } else { 0 }
        })
    }

    /// Fleets of every mission, missiles, both halves of a trade, transports to
    /// and from a treasury, a joint attack and an open listing.
    async fn fill_the_sky(&self) {
        let leader = &self.leader;
        let home = self.planet(leader).await;
        let mut attack = String::new();
        for (mission, target, ship, metal) in [
            ("transport", ("planet", 3), ("large_cargo", 5), 1_000),
            ("attack", ("planet", 3), ("light_fighter", 100), 0),
            ("destroy", ("moon", 3), ("deathstar", 2), 0),
            ("espionage", ("planet", 3), ("espionage_probe", 1), 0),
            ("harvest", ("debris", 3), ("recycler", 1), 0),
            ("colonize", ("empty_coordinate", 7), ("colony_ship", 1), 0),
            ("expedition", ("expedition_slot", 16), ("large_cargo", 5), 0),
        ] {
            let order = self.flight(leader, mission, target, ship, metal).await;
            let sent = self.act(leader, "/api/fleet/send", order).await;
            if mission == "attack" {
                attack = sent["data"]["fleet"]["fleetId"].as_str().unwrap().into();
            }
        }
        let group = self
            .act(leader, "/api/acs", json!({ "fleetId": attack }))
            .await;
        let group = format!("/api/acs/{}", group["data"]["groupId"]);
        let invitation = json!({"username": "Ally"});
        self.act(leader, &format!("{group}/invitations"), invitation)
            .await;
        let ally_home = self.planet(&self.ally).await;
        self.act(
            &self.ally,
            &format!("{group}/join"),
            json!({"commandId": "join", "originPlanetId": ally_home.to_string(),
                   "ships": [{"shipType": "light_fighter", "count": 50}]}),
        )
        .await;
        let order = self
            .flight(
                &self.ally,
                "acs_defend",
                ("planet", 1),
                ("light_fighter", 10),
                0,
            )
            .await;
        self.act(&self.ally, "/api/fleet/send", order).await;
        // To a moon of their own.
        self.sql(&format!(
            "INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields)
             SELECT id, user_id, universe_id, 'Base', 8000, 20 FROM planets WHERE id = {home}"
        ))
        .await;
        let order = self
            .flight(leader, "deploy", ("moon", 1), ("small_cargo", 5), 2_000)
            .await;
        self.act(leader, "/api/fleet/send", order).await;
        self.act(leader, "/api/missiles/launch", self.strike(home, "strike"))
            .await;
        self.act(
            &self.ally,
            "/api/alliance/treasury/deposit",
            self.transfer(ally_home, "in"),
        )
        .await;
        self.sql("UPDATE alliances SET metal_treasury = 9000 WHERE id = 1")
            .await;
        self.act(
            leader,
            "/api/alliance/treasury/withdraw",
            self.transfer(home, "out"),
        )
        .await;
        let dora_home = self.planet(&self.dora).await;
        let sold = self
            .act(
                &self.dora,
                "/api/marketplace/listings",
                self.listing(dora_home, "sold"),
            )
            .await;
        self.act(
            &self.emil,
            &format!(
                "/api/marketplace/listings/{}/accept",
                sold["data"]["listing"]["id"]
            ),
            json!({"commandId": "buy", "planetId": self.planet(&self.emil).await,
                   "ships": {"large_cargo": 500}}),
        )
        .await;
        self.act(
            leader,
            "/api/marketplace/listings",
            self.listing(home, "open"),
        )
        .await;
    }

    fn strike(&self, planet: i32, command: &str) -> Value {
        json!({"commandId": command, "originPlanetId": planet.to_string(), "targetGalaxy": 1,
               "targetSystem": 1, "targetPosition": 3, "missiles": 2})
    }

    fn transfer(&self, planet: i32, command: &str) -> Value {
        json!({"commandId": command, "planetId": planet, "metal": 700,
               "ships": {"large_cargo": 10}})
    }

    fn listing(&self, planet: i32, command: &str) -> Value {
        json!({"commandId": command, "planetId": planet,
               "offered": {"resource": "metal", "amount": 30000},
               "wanted": {"resource": "crystal", "amount": 20000},
               "ships": {"large_cargo": 500}})
    }

    /// Metal, crystal, deuterium and ships, wherever they are.
    async fn wealth(&self) -> Vec<i64> {
        let ships = "small_cargo + large_cargo + light_fighter + recycler + espionage_probe
                     + colony_ship + deathstar";
        let mut wealth = Vec::new();
        for resource in ["metal", "crystal", "deuterium"] {
            let reserve = if resource == "deuterium" {
                "fuel_reserved"
            } else {
                "0"
            };
            wealth.push(
                self.number(&format!(
                    "SELECT ((SELECT SUM({resource}) FROM planets)
                           + (SELECT COALESCE(SUM({resource}), 0) FROM moons)
                           + (SELECT COALESCE(SUM(cargo_{resource}), 0) FROM fleets)
                           + (SELECT COALESCE(SUM({resource}_treasury), 0) FROM alliances)
                           + (SELECT COALESCE(SUM({resource}), 0) FROM alliance_treasury_deliveries
                              WHERE status = 'under_way' AND direction = 'withdrawal')
                           + (SELECT COALESCE(SUM({reserve} + CASE WHEN offered_resource = '{resource}'
                                  THEN offered_amount + fee_amount ELSE 0 END), 0)
                              FROM market_listings WHERE status = 'open'))::BIGINT"
                ))
                .await,
            );
        }
        wealth.push(
            self.number(&format!(
                "SELECT ((SELECT SUM({ships}) FROM planets)
                       + (SELECT COALESCE(SUM({ships}), 0) FROM moons)
                       + (SELECT COALESCE(SUM(current_count), 0) FROM fleet_mission_ships)
                       + (SELECT COALESCE(SUM(small_cargo + large_cargo), 0) FROM market_listings
                          WHERE status = 'open'))::BIGINT"
            ))
            .await,
        );
        wealth
    }

    /// One round of every job that has a part in this.
    async fn round(&self) {
        self.database.advance_universe_landing().await.unwrap();
        let fleets = self
            .database
            .process_due_fleet_missions("landing", 100, 30)
            .await
            .unwrap();
        assert_eq!(fleets.failed, 0, "{fleets:?}");
        let missiles = self
            .database
            .process_due_missile_attacks(100)
            .await
            .unwrap();
        assert_eq!(missiles.failed, 0, "{missiles:?}");
        let market = self.database.end_due_market_listings().await.unwrap();
        assert!(market.errors.is_empty(), "{market:?}");
    }

    async fn state(&self, universe: i64) -> String {
        self.client
            .query_one("SELECT state FROM universes WHERE id = $1", &[&universe])
            .await
            .unwrap()
            .get(0)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn universes_with_fleets_of_every_mission_land_and_merge() {
    let world = World::create().await;
    world
        .sql(
            r#"UPDATE config_parameters
               SET current_value = '{"nothing": 100, "metal": 0, "darkMatter": 0, "shipLoss": 0}'
               WHERE parameter_key = 'fleet.expedition_outcomes'"#,
        )
        .await;
    world.fill_the_sky().await;
    // The fleet for the ally arrives and holds.
    world
        .sql("UPDATE fleets SET phase_due_at = departed_at WHERE mission_type = 'acs_defend'")
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
    world.round().await;
    let missions = world
        .number(
            "SELECT COUNT(DISTINCT mission_type) FROM fleets
             WHERE status IN ('outbound', 'holding', 'returning')",
        )
        .await;
    assert_eq!(missions, 12, "every mission there is");

    let ask = json!({"targetUniverseId": 1});
    let (status, body) = world.merge("POST", "/announcement", Some(ask)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let dry_run = &body["data"];
    assert_eq!(dry_run["announced"], false);
    assert_eq!(dry_run["plan"]["canRun"], true, "{dry_run}");
    assert_eq!(dry_run["underWay"]["fleets"], 14, "{dry_run}");
    assert_eq!(dry_run["underWay"]["missiles"], 1);
    assert_eq!(dry_run["underWay"]["jointAttacks"], 1);
    assert_eq!(dry_run["underWay"]["listings"], 2);
    assert!(dry_run["underWay"]["lastHomeAt"].is_number());
    for hours in [0, 337] {
        let order = json!({"targetUniverseId": 1, "dryRun": false, "landingHours": hours});
        let (status, body) = world.merge("POST", "/announcement", Some(order)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }

    let announced = world.announce(true).await;
    let until = &announced["data"]["progress"]["landing"]["until"];
    let order = json!({"targetUniverseId": 1, "dryRun": false});
    let (status, body) = world.merge("POST", "/announcement", Some(order)).await;
    assert_eq!(
        (status, &body["code"]),
        (StatusCode::CONFLICT, &json!("merge_running"))
    );

    // Nothing new starts, in both universes, and players learn why.
    let (leader, ally) = (&world.leader, &world.ally);
    let home = world.planet(leader).await;
    let open_group = world
        .number("SELECT acs_group_id::BIGINT FROM fleets WHERE mission_type = 'acs_join'")
        .await;
    let transport =
        |player| world.flight(player, "transport", ("planet", 1), ("small_cargo", 1), 5);
    let guest = world
        .number("SELECT id::BIGINT FROM fleets WHERE status = 'holding'")
        .await;
    let open = world
        .number("SELECT id FROM market_listings WHERE status = 'open'")
        .await;
    for (player, path, order) in [
        (ally, "/api/fleet/send".to_string(), transport(ally).await),
        (ally, "/api/fleet/preview".into(), transport(ally).await),
        (
            &world.emil,
            "/api/fleet/send".into(),
            transport(&world.emil).await,
        ),
        (
            leader,
            format!("/api/acs/{open_group}/invitations"),
            json!({"username": "Target"}),
        ),
        (
            leader,
            format!("/api/depot/{home}/supply"),
            json!({"commandId": "more", "fleetId": guest.to_string(), "holdSeconds": 600}),
        ),
        (
            leader,
            "/api/missiles/launch".into(),
            world.strike(home, "again"),
        ),
        (
            leader,
            "/api/marketplace/listings".into(),
            world.listing(home, "again"),
        ),
        (
            ally,
            format!("/api/marketplace/listings/{open}/accept"),
            json!({"commandId": "late", "planetId": world.planet(ally).await,
                   "ships": {"large_cargo": 500}}),
        ),
        (
            leader,
            "/api/alliance/treasury/deposit".into(),
            world.transfer(home, "again"),
        ),
        (
            leader,
            "/api/alliance/treasury/withdraw".into(),
            world.transfer(home, "more"),
        ),
    ] {
        let (status, body) = world.post(player, &path, order).await;
        assert_eq!(status, StatusCode::CONFLICT, "{path}: {body}");
        assert_eq!(body["code"], "universe_merging", "{path}: {body}");
        assert_eq!(&body["until"], until);
        assert!(body["notice"]["pt-PT"].as_str().unwrap().contains("Vega"));
    }
    let (_, list) = call(&world.app, "GET", "/api/universe", &world.dora, None).await;
    for universe in list["data"].as_array().unwrap() {
        assert_eq!(&universe["merge"]["until"], until, "{universe}");
    }

    let before = world.wealth().await;
    // Until the time is over fleets are left alone, and only the listing ends.
    world.round().await;
    let progress = world.progress().await;
    assert_eq!(progress["phase"], "announced", "{progress}");
    assert_eq!(progress["lastError"], Value::Null);
    assert_eq!(progress["landing"]["underWay"]["fleets"], 14, "{progress}");
    assert_eq!(progress["landing"]["underWay"]["listings"], 1);
    assert_eq!(world.wealth().await, before);
    let told = world
        .number(
            "SELECT COUNT(DISTINCT user_id) FROM notifications AS notice
             JOIN notification_types AS kind ON kind.id = notice.notification_type_id
             WHERE kind.type_name = 'system_announcement'",
        )
        .await;
    assert_eq!(told, 6, "every player of both universes, once");

    world
        .sql("UPDATE universe_merges SET landing_until = now() WHERE phase = 'announced'")
        .await;
    let mut rounds = 0;
    while world.progress().await["phase"] == "announced" {
        rounds += 1;
        assert!(rounds < 8, "{}", world.progress().await);
        world.round().await;
    }
    println!("landed in {rounds} rounds");
    assert_eq!(world.state(1).await, "maintenance");
    assert_eq!(world.wealth().await, before, "nothing is gained or lost");
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM market_listings WHERE status = 'completed'")
            .await,
        1,
        "the agreed trade was carried out"
    );
    while world
        .database
        .advance_universe_merge()
        .await
        .unwrap()
        .is_some()
    {}
    assert_eq!(world.progress().await["phase"], "done");
    assert_eq!(world.wealth().await, before);
    assert_eq!(world.state(world.source).await, "closed");
    assert_eq!(
        world.state(1).await,
        "online",
        "players go on by themselves"
    );
    let order = world
        .flight(
            &world.emil,
            "transport",
            ("planet", 1),
            ("small_cargo", 1),
            5,
        )
        .await;
    world.act(&world.emil, "/api/fleet/send", order).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn staff_can_start_the_merge_themselves_and_cancel_until_it_switches() {
    let world = World::create().await;
    let order = |command: &str| {
        let command = command.to_string();
        let world = &world;
        async move {
            let mut order = world
                .flight(
                    &world.emil,
                    "transport",
                    ("planet", 2),
                    ("small_cargo", 1),
                    5,
                )
                .await;
            order["commandId"] = json!(command);
            world.post(&world.emil, "/api/fleet/send", order).await.0
        }
    };
    assert_eq!(order("one").await, StatusCode::OK);

    // Maintenance holds the fleet, so there is nothing to wait for.
    let path = |what: &str| format!("/api/universe/1/maintenance/{what}");
    world.act(&world.owner, &path("start"), json!({})).await;
    let ask = json!({"targetUniverseId": 1, "dryRun": false});
    let (status, body) = world.merge("POST", "/announcement", Some(ask)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        body["plan"]["blockers"][0]["code"],
        "maintenance_holds_fleets"
    );
    world.act(&world.owner, &path("stop"), json!({})).await;

    world.announce(false).await;
    assert_eq!(order("two").await, StatusCode::CONFLICT);
    let (status, body) = world.merge("DELETE", "", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(order("three").await, StatusCode::OK, "all is as before");

    world.announce(false).await;
    let plan = || async {
        let (_, body) = world
            .merge("PATCH", "", Some(json!({"targetUniverseId": 1})))
            .await;
        body["data"]["plan"].clone()
    };
    let start = |plan: Value| {
        let order = json!({"targetUniverseId": 1, "dryRun": false, "planId": plan["planId"]});
        world.merge("PATCH", "", Some(order))
    };
    let early = plan().await;
    assert_eq!(early["canRun"], false);
    let (status, body) = start(early).await;
    assert_eq!(
        (status, &body["code"]),
        (StatusCode::CONFLICT, &json!("merge_blocked"))
    );
    assert_eq!(world.state(1).await, "online", "a refusal changes nothing");

    world
        .sql("UPDATE universe_merges SET landing_until = now() WHERE phase = 'announced'")
        .await;
    for _ in 0..4 {
        world.round().await;
    }
    let progress = world.progress().await;
    assert_eq!(progress["phase"], "announced", "staff wanted to start it");
    assert_eq!(progress["landing"]["isOver"], true, "{progress}");
    let ready = plan().await;
    assert_eq!(ready["canRun"], true, "{ready}");
    let (status, body) = start(ready.clone()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["data"]["progress"]["phase"], "settling");
    assert_eq!(world.state(world.source).await, "maintenance");

    // Given up after the start: both are in play again.
    let (status, body) = world.merge("DELETE", "", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for universe in [1, world.source] {
        assert_eq!(world.state(universe).await, "online");
    }
    assert_eq!(order("four").await, StatusCode::OK);
    let kinds = world
        .number(
            "SELECT COUNT(DISTINCT action) FROM universe_changes
             WHERE action IN ('merge_announced', 'merge_started')",
        )
        .await;
    assert_eq!(kinds, 2, "both are in the history");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_a_superadmin_with_a_recent_proof_announces_and_no_launch_slips_past() {
    let world = World::create().await;
    let uri = format!("/api/universe/{}/merge/announcement", world.source);
    let order = json!({"targetUniverseId": 1, "dryRun": false});
    let master = sign_in(&world._db, "Master", "game_master").await;
    for actor in [&world.leader, &master] {
        let (status, body) = call(&world.app, "POST", &uri, actor, Some(order.clone())).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }
    let shift = |sign: &str| {
        format!(
            "UPDATE auth_sessions SET authenticated_at = authenticated_at {sign} INTERVAL '11 minutes'
             WHERE user_id = {}",
            world.owner.id
        )
    };
    world.sql(&shift("-")).await;
    let (status, body) = world
        .merge("POST", "/announcement", Some(order.clone()))
        .await;
    assert_eq!(
        (status, &body["code"]),
        (StatusCode::FORBIDDEN, &json!("step_up_required"))
    );
    world.sql(&shift("+")).await;

    // Launches from both sides of the announcement: none commits after it.
    let mut orders = Vec::new();
    for number in 0..40 {
        let mut order = world
            .flight(
                &world.emil,
                "transport",
                ("planet", 1),
                ("small_cargo", 1),
                5,
            )
            .await;
        order["commandId"] = json!(format!("race-{number}"));
        orders.push(order);
    }
    // The helper of the requests stays on one thread; they still overlap.
    let local = tokio::task::LocalSet::new();
    let launches: Vec<_> = orders
        .into_iter()
        .map(|order| {
            let (app, emil) = (world.app.clone(), world.emil.clone());
            local.spawn_local(async move {
                call(&app, "POST", "/api/fleet/send", &emil, Some(order)).await
            })
        })
        .collect();
    let flying = "SELECT COUNT(*) FROM fleets WHERE status = 'outbound'";
    let (answers, at_announcement) = local
        .run_until(async {
            tokio::time::sleep(std::time::Duration::from_millis(60)).await;
            world.announce(true).await;
            let at_announcement = world.number(flying).await;
            let mut answers = Vec::new();
            for launch in launches {
                answers.push(launch.await.unwrap());
            }
            (answers, at_announcement)
        })
        .await;
    let sent = answers.iter().filter(|(status, _)| status.is_success());
    let sent = sent.count() as i64;
    println!("{sent} of 40 left before the announcement");
    assert_eq!(world.number(flying).await, at_announcement);
    assert_eq!(sent, at_announcement);
    for (status, body) in answers {
        assert!(
            status.is_success() || body["code"] == "universe_merging",
            "{status} {body}"
        );
    }
}

/// Statements that wait for a lock now.
async fn waiting(world: &World) -> i64 {
    world
        .number(
            "SELECT COUNT(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .await
}

/// Requests pass the check of the universe while it is online, wait for a row, and
/// go on when the merge has begun.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn orders_that_waited_while_the_merge_began_hear_of_the_maintenance() {
    let world = World::create().await;
    let (leader, ally) = (&world.leader, &world.ally);
    let home = world.planet(leader).await;
    let sold = world
        .act(
            leader,
            "/api/marketplace/listings",
            world.listing(home, "sold"),
        )
        .await["data"]["listing"]["id"]
        .clone();
    let attack = world
        .flight(leader, "attack", ("planet", 3), ("light_fighter", 9), 0)
        .await;
    let sent = world.act(leader, "/api/fleet/send", attack).await;
    let attack = &sent["data"]["fleet"]["fleetId"];
    let guest = world
        .flight(ally, "acs_defend", ("planet", 1), ("light_fighter", 10), 0)
        .await;
    let sent = world.act(ally, "/api/fleet/send", guest).await;
    let guest = sent["data"]["fleet"]["fleetId"].clone();
    world
        .sql("UPDATE fleets SET phase_due_at = departed_at WHERE mission_type = 'acs_defend'")
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
    world.round().await;
    let transport = world
        .flight(leader, "transport", ("planet", 2), ("small_cargo", 1), 5)
        .await;
    let accept = json!({"commandId": "buy", "planetId": world.planet(ally).await,
                        "ships": {"large_cargo": 500}});
    let orders = [
        (leader, "/api/fleet/send".to_string(), transport.clone()),
        (leader, "/api/fleet/preview".into(), transport),
        (
            leader,
            "/api/missiles/launch".into(),
            world.strike(home, "strike"),
        ),
        (
            leader,
            "/api/missiles/preview".into(),
            world.strike(home, "look"),
        ),
        (
            leader,
            "/api/marketplace/listings".into(),
            world.listing(home, "new"),
        ),
        (
            ally,
            format!("/api/marketplace/listings/{sold}/accept"),
            accept,
        ),
        (
            leader,
            "/api/alliance/treasury/deposit".into(),
            world.transfer(home, "in"),
        ),
        (leader, "/api/acs".into(), json!({ "fleetId": attack })),
        (
            leader,
            format!("/api/depot/{home}/supply"),
            json!({"commandId": "more", "fleetId": guest, "holdSeconds": 600}),
        ),
        (
            leader,
            format!("/api/marketplace/listings/{sold}"),
            json!({}),
        ),
    ];
    let mut holder = world._db.client().await;
    let begun = format!(
        "UPDATE universes SET state = 'maintenance', maintenance_started_at = now(),
             maintenance_notice = '{{\"en-US\": \"Joining\"}}' WHERE id = {}",
        world.source
    );
    for (player, path, order) in &orders {
        let lock = holder.transaction().await.unwrap();
        lock.query("SELECT id FROM users ORDER BY id FOR UPDATE", &[])
            .await
            .unwrap();
        lock.query("SELECT id FROM market_listings FOR UPDATE", &[])
            .await
            .unwrap();
        let began = async {
            while waiting(&world).await == 0 {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            lock.batch_execute(&begun).await.unwrap();
            lock.commit().await.unwrap();
        };
        // The seller takes the listing back; everything else is a POST.
        let method = if path.ends_with(&format!("listings/{sold}")) {
            "DELETE"
        } else {
            "POST"
        };
        let answered = call(&world.app, method, path, player, Some(order.clone()));
        let ((status, body), ()) =
            tokio::time::timeout(std::time::Duration::from_secs(30), async {
                tokio::join!(answered, began)
            })
            .await
            .unwrap_or_else(|_| panic!("{path} never waited for a lock"));
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{path}: {body}");
        assert_eq!(body["code"], "universe_maintenance", "{path}: {body}");
        assert_eq!(body["notice"]["en-US"], "Joining", "{path}");
        world
            .sql(
                "UPDATE universes SET state = 'online', maintenance_started_at = NULL,
                     maintenance_notice = NULL",
            )
            .await;
    }
}

#[tokio::test]
async fn account_age_limits_apply_to_new_actions_and_preserve_committed_orders() {
    let w = World::create().await;
    let leader = &w.leader;
    let home = w.planet(leader).await;
    let old = w
        .flight(leader, "attack", ("planet", 3), ("light_fighter", 10), 0)
        .await;
    let sent = w.act(leader, "/api/fleet/send", old.clone()).await;
    let group = w
        .act(
            leader,
            "/api/acs",
            json!({"fleetId":sent["data"]["fleet"]["fleetId"]}),
        )
        .await;
    let path = format!("/api/acs/{}", group["data"]["groupId"]);
    w.act(
        leader,
        &format!("{path}/invitations"),
        json!({"username":"Ally"}),
    )
    .await;
    let listing = w.listing(w.planet(&w.dora).await, "before");
    let market = "/api/marketplace/listings";
    let offered = w.act(&w.dora, market, listing.clone()).await;
    let buy = format!("{market}/{}/accept", offered["data"]["listing"]["id"]);
    let payment =
        json!({"commandId":"buy","planetId":w.planet(&w.emil).await,"ships":{"large_cargo":500}});
    w.sql("UPDATE config_parameters SET current_value='24' WHERE parameter_key IN ('access.attack_min_age_hours','access.trade_min_age_hours')").await;
    w.act(&w.dora, market, listing).await;
    w.act(leader, "/api/fleet/send", old.clone()).await;
    let mut attack = old;
    attack["commandId"] = json!("second-attack");
    let destroy = w
        .flight(leader, "destroy", ("moon", 3), ("deathstar", 2), 0)
        .await;
    for (actor, uri, order, code) in [
        (
            leader,
            "/api/fleet/preview",
            attack.clone(),
            "attack_account_age",
        ),
        (
            leader,
            "/api/fleet/send",
            attack.clone(),
            "attack_account_age",
        ),
        (leader, "/api/fleet/send", destroy, "attack_account_age"),
        (
            leader,
            "/api/missiles/preview",
            w.strike(home, "one"),
            "attack_account_age",
        ),
        (
            leader,
            "/api/missiles/launch",
            w.strike(home, "two"),
            "attack_account_age",
        ),
        (
            &w.ally,
            &format!("{path}/join"),
            json!({"commandId":"join","originPlanetId":w.planet(&w.ally).await.to_string(),
            "ships":[{"shipType":"light_fighter","count":50}]}),
            "attack_account_age",
        ),
        (
            &w.dora,
            market,
            w.listing(w.planet(&w.dora).await, "another"),
            "trade_account_age",
        ),
        (&w.emil, &buy, payment.clone(), "trade_account_age"),
    ] {
        let (status, answer) = w.post(actor, uri, order).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}: {answer}");
        assert_eq!(answer["code"], code, "{uri}: {answer}");
        assert!((1..=86400).contains(&answer["retryAfterSeconds"].as_i64().unwrap()));
    }
    for (mission, ship) in [
        ("transport", "large_cargo"),
        ("espionage", "espionage_probe"),
    ] {
        let flight = w.flight(leader, mission, ("planet", 3), (ship, 1), 0).await;
        w.act(leader, "/api/fleet/preview", flight).await;
    }
    w.sql(&format!(
        "UPDATE users SET created_at=now()-INTERVAL '1 day' WHERE id={}",
        w.emil.id
    ))
    .await;
    let (_, answer) = w.post(&w.emil, &buy, payment.clone()).await;
    assert_eq!(answer["code"], "seller_cannot_trade", "{answer}");
    w.sql(&format!("UPDATE universes SET game_settings=jsonb_build_object('access.attack_min_age_hours','0') WHERE id={}",w.source)).await;
    w.act(leader, "/api/fleet/send", attack).await;
    w.sql("UPDATE config_parameters SET current_value='0' WHERE parameter_key='access.trade_min_age_hours'").await;
    w.act(&w.emil, &buy, payment).await;
}
