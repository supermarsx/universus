use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::routes::build_router_with_dependencies;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use hyper::body::to_bytes;
use platform_db::{AccountCreateInput, AccountRow, AuthSessionCreateInput, Database};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tower::ServiceExt;

fn account_input(username: &str, email: &str) -> AccountCreateInput {
    AccountCreateInput {
        username: username.to_string(),
        email: email.to_string(),
        password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
    }
}

async fn token(database: &Database, account: &AccountRow) -> String {
    let config = platform_auth::AuthConfig {
        jwt_secret: "default-secret".to_string(),
        jwt_expiry_seconds: 86_400,
        ..platform_auth::AuthConfig::default()
    };
    let session_id = platform_auth::generate_secure_id();
    let family_id = platform_auth::generate_secure_id();
    let refresh_token = platform_auth::generate_opaque_refresh_token();
    let issue = database
        .create_auth_session(AuthSessionCreateInput {
            account_id: account.id.clone(),
            session_id,
            family_id,
            refresh_token_digest: platform_auth::refresh_token_digest(&refresh_token).to_vec(),
            refresh_expiry_seconds: config.refresh_expiry_seconds,
            max_active_sessions: config.max_sessions_per_user,
            device_label: Some("gameplay integration fixture".to_string()),
            ip_digest: None,
            user_agent_digest: None,
            account_throttle_digest: platform_auth::keyed_metadata_digest(
                b"gameplay-integration-test-key-at-least-32-bytes",
                account.email.as_bytes(),
            )
            .to_vec(),
        })
        .await
        .unwrap();
    platform_auth::generate_session_token_with_email(
        &config,
        &issue.principal.user_id,
        &issue.principal.username,
        Some(&issue.principal.email),
        &issue.principal.role,
        Some(issue.principal.universe_id),
        &issue.session_id,
        issue.principal.auth_epoch,
    )
    .unwrap()
}

fn request(method: &str, path: &str, token: &str, body: Option<Value>) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    if body.is_some() {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    request
        .body(
            body.map(|value| Body::from(value.to_string()))
                .unwrap_or_else(Body::empty),
        )
        .unwrap()
}

async fn json_body(response: axum::response::Response) -> Value {
    let bytes = to_bytes(response.into_body()).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signed_routes_use_authoritative_persisted_gameplay_state() {
    let db = TestDatabase::create().await;
    let client = db.client().await;

    let database = db.database();
    let first = database
        .register_account_with_starting_state(account_input("Commander", "one@example.com"))
        .await
        .unwrap();
    let second = database
        .register_account_with_starting_state(account_input("Rival", "two@example.com"))
        .await
        .unwrap();
    let first_planet = database
        .gameplay_planets_for_user(&first.id)
        .await
        .unwrap()
        .remove(0);
    let app = build_router_with_dependencies(
        "gameplay-test",
        Some(database.clone()),
        AccountRepository::from_environment(Some(database.clone())),
    );
    let first_token = token(&database, &first).await;
    let second_token = token(&database, &second).await;

    let planets = app
        .clone()
        .oneshot(request("GET", "/api/planets", &first_token, None))
        .await
        .unwrap();
    assert_eq!(planets.status(), StatusCode::OK);
    let planets = json_body(planets).await;
    assert_eq!(planets["data"].as_array().unwrap().len(), 1);
    assert_eq!(planets["data"][0]["id"], first_planet.id);
    let home = &planets["data"][0];
    let account = database
        .gameplay_account_resources(&first.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(home["accountDarkMatter"], account.dark_matter);
    let resources = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/planets/{}/resources", first_planet.id),
            &first_token,
            None,
        ))
        .await
        .unwrap();
    let direct = json_body(resources).await;
    assert_eq!(home["resources"]["planetId"], first_planet.id);
    for field in [
        "productionPerHour",
        "energy",
        "productionBreakdown",
        "storageCap",
        "productionFactor",
        "onVacation",
        "raidPercent",
    ] {
        assert_eq!(home["resources"][field], direct["data"][field], "{field}");
    }

    let forbidden = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/planets/{}", first_planet.id),
            &second_token,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(forbidden.status(), StatusCode::NOT_FOUND);

    for (method, path, body) in [
        (
            "GET",
            format!("/api/planets/{}/buildings", first_planet.id),
            None,
        ),
        (
            "GET",
            format!("/api/planets/{}/build-queue", first_planet.id),
            None,
        ),
        (
            "GET",
            format!("/api/planets/{}/energy", first_planet.id),
            None,
        ),
        (
            "POST",
            format!("/api/planets/{}/production-preview", first_planet.id),
            Some(json!({
                "metalMine":100,"crystalMine":100,"deuteriumSynthesizer":100,
                "solarPlant":100,"fusionReactor":100,"solarSatellite":100,"autoBalance":true
            })),
        ),
        (
            "POST",
            format!("/api/planets/{}/build-quote", first_planet.id),
            Some(json!({"buildingType": "metalMine"})),
        ),
    ] {
        let response = app
            .clone()
            .oneshot(request(method, &path, &second_token, body))
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::NOT_FOUND,
            "{method} {path} exposed another player's planet"
        );
        let response = json_body(response).await;
        assert_eq!(response["success"], false);
        assert_eq!(response["error"], "Planet not found");
        assert!(response.get("data").is_none());
    }

    let catalog = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/planets/{}/buildings", first_planet.id),
            &first_token,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(catalog.status(), StatusCode::OK);
    let catalog = json_body(catalog).await;
    assert_eq!(catalog["data"].as_array().unwrap().len(), 16);
    let metal_mine = catalog["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|building| building["buildingType"] == "metalMine")
        .unwrap();
    assert_eq!(metal_mine["available"], true);
    assert_eq!(metal_mine["quote"]["currentLevel"], 0);
    assert_eq!(metal_mine["quote"]["nextLevel"], 1);
    assert_eq!(metal_mine["quote"]["metal"], 60);
    assert_eq!(metal_mine["quote"]["crystal"], 15);
    assert_eq!(metal_mine["quote"]["timeSeconds"], 108);
    let fusion_reactor = catalog["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|building| building["buildingType"] == "fusionReactor")
        .unwrap();
    assert_eq!(fusion_reactor["available"], false);
    assert!(fusion_reactor["unavailableReason"]
        .as_str()
        .unwrap()
        .contains("Missing prerequisite"));

    let quote = app
        .clone()
        .oneshot(request(
            "POST",
            &format!("/api/planets/{}/build-quote", first_planet.id),
            &first_token,
            Some(json!({"buildingType": "metalMine"})),
        ))
        .await
        .unwrap();
    assert_eq!(quote.status(), StatusCode::OK);
    let quote = json_body(quote).await;
    assert_eq!(quote["data"]["planetId"], first_planet.id);
    assert_eq!(quote["data"]["buildingType"], "metalMine");
    assert_eq!(quote["data"]["metal"], 60);
    assert_eq!(quote["data"]["crystal"], 15);
    assert_eq!(quote["data"]["timeSeconds"], 108);

    // Spoofed prices and durations are ignored; the canonical level-one metal
    // mine quote is 60 metal, 15 crystal, and 108 seconds at speed one.
    let building = app
        .clone()
        .oneshot(request(
            "POST",
            &format!("/api/planets/{}/build", first_planet.id),
            &first_token,
            Some(json!({
                "buildingType": "metalMine",
                "metalCost": 0,
                "crystalCost": 0,
                "durationSeconds": 0
            })),
        ))
        .await
        .unwrap();
    assert_eq!(building.status(), StatusCode::OK);
    let building = json_body(building).await;
    assert_eq!(building["data"]["levelTarget"], 1);
    assert_eq!(building["data"]["finishesInSeconds"], 108);
    let construction_queue = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/planets/{}/build-queue", first_planet.id),
            &first_token,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(construction_queue.status(), StatusCode::OK);
    let construction_queue = json_body(construction_queue).await;
    assert_eq!(construction_queue["data"].as_array().unwrap().len(), 1);
    assert_eq!(construction_queue["data"][0]["buildingType"], "metalMine");
    assert_eq!(construction_queue["data"][0]["name"], "Metal Mine");
    assert_eq!(construction_queue["data"][0]["levelTarget"], 1);
    let after_build = database
        .gameplay_planet_for_user(&first.id, &first_planet.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_build.metal, first_planet.metal - 60);
    assert_eq!(after_build.crystal, first_planet.crystal - 15);

    client
        .execute(
            "UPDATE construction_queue SET end_time = now() - interval '1 second'
             WHERE planet_id = $1 AND status = 'queued'",
            &[&first_planet.id.parse::<i32>().unwrap()],
        )
        .await
        .unwrap();
    database.process_due_gameplay_queues(10).await.unwrap();

    let missing_research_prerequisite = app
        .clone()
        .oneshot(request(
            "POST",
            "/api/research/start",
            &first_token,
            Some(json!({
                "planetId": first_planet.id,
                "technologyType": "energyTechnology"
            })),
        ))
        .await
        .unwrap();
    assert_eq!(
        missing_research_prerequisite.status(),
        StatusCode::BAD_REQUEST
    );
    let missing_research_prerequisite = json_body(missing_research_prerequisite).await;
    let prerequisite_error = missing_research_prerequisite["error"].as_str().unwrap();
    let normalized_prerequisite = prerequisite_error
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect::<String>();
    assert!(normalized_prerequisite.contains("researchlab"));
    assert!(prerequisite_error.contains("level 1"));

    let research_planet = database
        .gameplay_provision_planet_at_next_coordinate(&first.id, "Research Nexus")
        .await
        .unwrap();
    client
        .execute(
            "UPDATE planets SET research_lab = 1 WHERE id = $1",
            &[&first_planet.id.parse::<i32>().unwrap()],
        )
        .await
        .unwrap();
    client
        .execute(
            "UPDATE planets
             SET research_lab = 5, metal = 0, crystal = 800, deuterium = 400,
                 last_resource_update = clock_timestamp()
             WHERE id = $1",
            &[&research_planet.id.parse::<i32>().unwrap()],
        )
        .await
        .unwrap();
    let research_cost = app
        .clone()
        .oneshot(request(
            "POST",
            "/api/research/energyTechnology/cost",
            &first_token,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(research_cost.status(), StatusCode::OK);
    let research_cost = json_body(research_cost).await;
    assert_eq!(research_cost["data"]["planetId"], research_planet.id);
    assert_eq!(research_cost["data"]["nextLevel"], 1);
    assert_eq!(research_cost["data"]["metal"], 0);
    assert_eq!(research_cost["data"]["crystal"], 800);
    assert_eq!(research_cost["data"]["deuterium"], 400);
    assert_eq!(research_cost["data"]["timeSeconds"], 480);

    let before_research = database
        .gameplay_planet_for_user(&first.id, &research_planet.id)
        .await
        .unwrap()
        .unwrap();
    let research_payload = json!({
        // Backwards-compatible stale/incorrect selectors cannot override the
        // server-owned highest-lab choice used by the displayed quote.
        "planetId": first_planet.id,
        "technologyType": "energyTechnology",
        "metalCost": 999999999,
        "crystalCost": 0,
        "deuteriumCost": 0,
        "durationSeconds": 0
    });
    let research_a = app.clone().oneshot(request(
        "POST",
        "/api/research/start",
        &first_token,
        Some(research_payload.clone()),
    ));
    let research_b = app.clone().oneshot(request(
        "POST",
        "/api/research/start",
        &first_token,
        Some(research_payload),
    ));
    let (research_a, research_b) = tokio::join!(research_a, research_b);
    let research_a = research_a.unwrap();
    let research_b = research_b.unwrap();
    assert!(matches!(
        (research_a.status(), research_b.status()),
        (StatusCode::OK, StatusCode::CONFLICT) | (StatusCode::CONFLICT, StatusCode::OK)
    ));
    let after_research = database
        .gameplay_planet_for_user(&first.id, &research_planet.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_research.metal, before_research.metal);
    assert_eq!(after_research.crystal, before_research.crystal - 800);
    assert_eq!(after_research.deuterium, before_research.deuterium - 400);
    let research_queue = app
        .clone()
        .oneshot(request("GET", "/api/research/queue", &first_token, None))
        .await
        .unwrap();
    assert_eq!(research_queue.status(), StatusCode::OK);
    let research_queue = json_body(research_queue).await;
    assert_eq!(research_queue["data"].as_array().unwrap().len(), 1);
    assert_eq!(research_queue["data"][0]["techId"], "energy_technology");
    assert_eq!(research_queue["data"][0]["levelTarget"], 1);
    assert_eq!(research_queue["data"][0]["planetId"], research_planet.id);
    client
        .execute(
            "UPDATE research_queue SET end_time = now() - interval '1 second'
             WHERE user_id = $1 AND status = 'queued'",
            &[&first.id.parse::<i32>().unwrap()],
        )
        .await
        .unwrap();
    database.process_due_gameplay_queues(10).await.unwrap();

    // The resource payload exposes the exact signed fusion/energy vector used
    // by persistence, so a draining stockpile and throttled mines are visible
    // instead of being mislabeled as zero production.
    client
        .execute(
            "UPDATE planets
             SET metal = 0, crystal = 0, deuterium = 1000,
                 metal_mine = 20, crystal_mine = 0,
                 deuterium_synthesizer = 0, solar_plant = 0,
                 fusion_reactor = 10, solar_satellite = 0,
                 metal_production_remainder = 0,
                 crystal_production_remainder = 0,
                 deuterium_production_remainder = 0,
                 last_resource_update = clock_timestamp()
             WHERE id = $1",
            &[&first_planet.id.parse::<i32>().unwrap()],
        )
        .await
        .unwrap();
    let projection = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/planets/{}/resources", first_planet.id),
            &first_token,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(projection.status(), StatusCode::OK);
    let projection = json_body(projection).await;
    assert!(
        projection["data"]["productionPerHour"]["deuterium"]
            .as_i64()
            .unwrap()
            < 0
    );
    assert_eq!(
        projection["data"]["productionBreakdown"]["deuteriumGrossPerHour"],
        0
    );
    assert!(
        projection["data"]["productionBreakdown"]["fusionFuelPerHour"]
            .as_i64()
            .unwrap()
            > 0
    );
    assert!(projection["data"]["energy"]["supply"].as_i64().unwrap() > 0);
    assert!(
        projection["data"]["energy"]["demand"].as_i64().unwrap()
            > projection["data"]["energy"]["supply"].as_i64().unwrap()
    );
    assert!(projection["data"]["energy"]["net"].as_i64().unwrap() < 0);
    assert!(projection["data"]["productionFactor"].as_f64().unwrap() > 0.0);
    assert!(projection["data"]["productionFactor"].as_f64().unwrap() < 1.0);
    assert_eq!(projection["data"]["fusionOnline"], true);
    // CMB-010: what the tooltip of a resource says about raids.
    assert_eq!(projection["data"]["raidPercent"], 50.0);
    // ECO-010: the reactor empties the tank, and what comes after it is told too.
    let forecast = &projection["data"]["forecast"];
    assert!(forecast["perHour"]["deuterium"].as_f64().unwrap() < 0.0);
    assert!(forecast["stock"]["deuterium"].as_f64().unwrap() > 0.0);
    assert_eq!(forecast["drainedPerHour"]["deuterium"], 0.0);
    assert!(
        forecast["drainedPerHour"]["metal"].as_f64().unwrap()
            < forecast["perHour"]["metal"].as_f64().unwrap()
    );

    client
        .execute(
            "UPDATE planets
             SET metal_mine = 1, crystal_mine = 0,
                 deuterium_synthesizer = 0, solar_plant = 0,
                 fusion_reactor = 0, solar_satellite = 0,
                 research_lab = 12, shipyard = 12, robotics_factory = 10,
                  nanite_factory = 2, energy = 1000000,
                  metal = 100000000, crystal = 100000000, deuterium = 100000000,
                  last_resource_update = clock_timestamp()
             WHERE id = $1",
            &[&first_planet.id.parse::<i32>().unwrap()],
        )
        .await
        .unwrap();
    client
        .execute(
            "UPDATE research
             SET energy_technology = 20, combustion_drive = 20,
                 impulse_drive = 20, hyperspace_technology = 20,
                 hyperspace_drive = 20, espionage_technology = 20,
                 computer_technology = 20, laser_technology = 20,
                 ion_technology = 20, plasma_technology = 20,
                 graviton_technology = 1, shielding_technology = 20,
                 armor_technology = 20
             WHERE user_id = $1",
            &[&first.id.parse::<i32>().unwrap()],
        )
        .await
        .unwrap();

    let preview = app
        .clone()
        .oneshot(request(
            "POST",
            &format!("/api/shipyard/{}/build-preview", first_planet.id),
            &first_token,
            Some(json!({"ship_type": "smallCargo", "count": 2})),
        ))
        .await
        .unwrap();
    assert_eq!(preview.status(), StatusCode::OK);
    let preview = json_body(preview).await;
    assert_eq!(preview["data"]["totalMetal"], 4_000);
    assert_eq!(preview["data"]["totalCrystal"], 4_000);

    let ships = app
        .clone()
        .oneshot(request(
            "POST",
            "/api/shipyard/build",
            &first_token,
            Some(json!({
                "planetId": first_planet.id,
                "shipType": "smallCargo",
                "quantity": 2,
                "totalMetal": 0,
                "completesInSeconds": 0
            })),
        ))
        .await
        .unwrap();
    assert_eq!(ships.status(), StatusCode::OK);
    let ships = json_body(ships).await;
    assert_eq!(ships["data"]["quantity"], 2);
    assert_eq!(
        ships["data"]["completesInSeconds"],
        preview["data"]["totalBuildTimeSeconds"]
    );

    let resources = app
        .clone()
        .oneshot(request("GET", "/api/account/resources", &first_token, None))
        .await
        .unwrap();
    assert_eq!(resources.status(), StatusCode::OK);
    let resources = json_body(resources).await;
    assert_eq!(resources["data"]["metal"], 99_996_000);

    let restarted = db.database();
    let restarted_app = build_router_with_dependencies(
        "gameplay-restart-test",
        Some(restarted.clone()),
        AccountRepository::from_environment(Some(restarted)),
    );
    let queue = restarted_app
        .oneshot(request(
            "GET",
            &format!("/api/shipyard/{}/queue", first_planet.id),
            &first_token,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(queue.status(), StatusCode::OK);
    let queue = json_body(queue).await;
    assert_eq!(queue["data"][0]["shipType"], "smallCargo");
    assert_eq!(queue["data"][0]["count"], 2);
    let first = &queue["data"][0];
    assert!(
        first["nextUnitInSeconds"].as_i64().unwrap()
            < first["completesInSeconds"].as_i64().unwrap()
    );
}

/// Defences, waiting orders and cancellation as a player sees them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn defences_are_ordered_and_cancelled_through_the_routes() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = database
        .register_account_with_starting_state(account_input("Commander", "one@example.com"))
        .await
        .unwrap();
    let rival = database
        .register_account_with_starting_state(account_input("Rival", "two@example.com"))
        .await
        .unwrap();
    let planet = database
        .gameplay_planets_for_user(&player.id)
        .await
        .unwrap()
        .remove(0);
    let app = build_router_with_dependencies(
        "defence-test",
        Some(database.clone()),
        AccountRepository::from_environment(Some(database.clone())),
    );
    let player_token = token(&database, &player).await;
    let rival_token = token(&database, &rival).await;
    let call = |method: &'static str, path: String, token: String, body: Option<Value>| {
        let app = app.clone();
        async move {
            let response = app
                .oneshot(request(method, &path, &token, body))
                .await
                .unwrap();
            (response.status(), json_body(response).await)
        }
    };
    let order = |unit: &str, quantity: i64| {
        call(
            "POST",
            "/api/shipyard/build".to_string(),
            player_token.clone(),
            Some(json!({"planetId": planet.id, "shipType": unit, "quantity": quantity})),
        )
    };

    let (status, body) = order("rocketLauncher", 1).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body["error"],
        "Missing prerequisite: Shipyard level 1 (current 0)"
    );
    client
        .batch_execute(
            "UPDATE planets SET shipyard = 1, metal = 15000, crystal = 15000;
             UPDATE research SET shielding_technology = 2, weapons_technology = 3, armor_technology = 1, impulse_drive = 5;",
        )
        .await
        .unwrap();

    let options = format!("/api/shipyard/{}/build-options", planet.id);
    let (_, body) = call("GET", options, player_token.clone(), None).await;
    let options = body["data"].as_array().unwrap();
    let dome = options
        .iter()
        .find(|option| option["shipType"] == "smallShieldDome")
        .unwrap();
    assert_eq!(dome["class"], "defence");
    assert_eq!(dome["maxPerPlanet"], 1);
    assert!(options
        .iter()
        .all(|option| option["shipType"] != "ionCannon" && option["available"] == true));
    let open = options.len();
    let every = format!("/api/shipyard/{}/build-options?locked=true", planet.id);
    let (_, body) = call("GET", every, player_token.clone(), None).await;
    let every = body["data"].as_array().unwrap();
    assert_eq!(every.len(), game_economy::Unit::ALL.len());
    let plans: Vec<_> = every
        .iter()
        .filter(|o| o.get("crawlerProgression").is_some())
        .collect();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0]["shipType"], "excavator");
    assert_eq!(plans[0]["crawlerProgression"][0]["active"], 0);
    assert_eq!(plans[0]["crawlerProgression"][0]["power"], 0.0);
    assert_eq!(every[..open], options[..]);
    for option in every {
        let unit = game_economy::Unit::parse(option["shipType"].as_str().unwrap()).unwrap();
        assert_eq!(
            option["baseStats"]["structure"],
            unit.spec().structure as f64
        );
        assert!(option["stats"]["rapidFire"].is_array());
        match unit {
            game_economy::Unit::AntiBallisticMissile => {
                assert_eq!(option["stats"], option["baseStats"])
            }
            game_economy::Unit::InterplanetaryMissile => {
                assert_eq!(option["stats"]["attack"], 15600.0)
            }
            _ => {}
        }
    }
    assert_eq!(dome["stats"]["speed"], 0);
    assert_eq!(
        dome["stats"]["shield"],
        dome["baseStats"]["shield"].as_f64().unwrap() * 1.2
    );
    let cargo = every
        .iter()
        .find(|row| row["shipType"] == "smallCargo")
        .unwrap();
    assert_eq!(cargo["available"], false);
    assert_eq!(cargo["baseStats"]["speed"], 5000);
    assert_eq!(cargo["baseStats"]["fuel"], 10.0);
    let stats = &cargo["stats"];
    assert_eq!(stats["attack"], 6.5);
    assert_eq!(stats["shield"], 12.0);
    assert_eq!(stats["hull"], 440.0);
    assert_eq!(stats["structure"], 4400.0);
    assert_eq!(stats["speed"], 20000);
    assert_eq!(stats["fuel"], 20.0);
    assert_eq!(stats["cargo"], 5000);
    assert!(stats["rapidFire"]
        .as_array()
        .unwrap()
        .contains(&json!({"shipType":"espionageProbe","value":5})));
    for option in &every[open..] {
        let unit = game_economy::Unit::parse(option["shipType"].as_str().unwrap()).unwrap();
        let cost = unit.spec().cost;
        assert_eq!(option["available"], false, "{unit}");
        assert_eq!(option["metal"], cost.metal, "{unit}");
        assert_eq!(option["crystal"], cost.crystal, "{unit}");
        assert_eq!(option["deuterium"], cost.deuterium, "{unit}");
        assert!(option.get("buildTimeSeconds").is_none(), "{unit}");
    }
    let wrong = format!("/api/shipyard/{}/build-options?locked=maybe", planet.id);
    let (status, _) = call("GET", wrong, player_token.clone(), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = order("smallShieldDome", 1).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let dome = body["data"]["orderId"].as_str().unwrap().to_string();
    let (status, body) = order("smallShieldDome", 1).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = order("rocketLauncher", 3).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body["error"],
        "Insufficient resources or available energy. Missing: 1000 metal"
    );
    let (status, _) = order("rocketLauncher", 10_000_001).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = order("rocketLauncher", 2).await;
    assert_eq!(status, StatusCode::OK);

    let queue = format!("/api/shipyard/{}/queue", planet.id);
    let (_, body) = call("GET", queue.clone(), player_token.clone(), None).await;
    assert_eq!(body["data"][0]["status"], "queued");
    assert_eq!(body["data"][1]["shipType"], "rocketLauncher");
    assert!(body["data"][1].get("nextUnitInSeconds").is_none());
    assert!(
        body["data"][1]["completesInSeconds"].as_i64().unwrap()
            > body["data"][0]["completesInSeconds"].as_i64().unwrap()
    );
    assert_eq!(body["data"][1]["status"], "waiting");

    let cancel = format!("{queue}/{dome}/cancel");
    let (status, _) = call("POST", cancel.clone(), rival_token.clone(), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = call("POST", cancel.clone(), player_token.clone(), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["cancelled"], true);
    assert_eq!(body["data"]["refundedMetal"], 10_000);
    assert_eq!(body["data"]["refundedCrystal"], 10_000);
    assert_eq!(body["data"]["delivered"], 0);
    let (status, _) = call("POST", cancel, player_token.clone(), None).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let build = format!("/api/planets/{}/build", planet.id);
    let mine = Some(json!({"buildingType": "metalMine"}));
    let (_, body) = call("POST", build, player_token.clone(), mine).await;
    let mine = body["data"]["queueId"].as_str().unwrap().to_string();
    let cancel = format!("/api/planets/{}/build-queue/{mine}/cancel", planet.id);
    let (status, body) = call("POST", cancel, player_token.clone(), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["refundedMetal"], 60);
    assert!(body["data"].get("delivered").is_none());

    client
        .batch_execute("UPDATE planets SET research_lab = 1, crystal = 5000, deuterium = 5000")
        .await
        .unwrap();
    let start = "/api/research/start".to_string();
    let technology = Some(json!({"technologyType": "computerTechnology"}));
    let (status, body) = call("POST", start, player_token.clone(), technology).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let research = body["data"]["queueId"].as_str().unwrap().to_string();
    let cancel = format!("/api/research/queue/{research}/cancel");
    let (status, _) = call("POST", cancel.clone(), rival_token, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = call("POST", cancel, player_token, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["refundedCrystal"], 400);
    assert_eq!(body["data"]["refundedDeuterium"], 600);
}

/// One player with a planet, and what is needed to send requests as them.
struct Api {
    client: tokio_postgres::Client,
    app: axum::Router,
    token: String,
    planet: String,
    // Dropped last: it removes the database.
    _db: TestDatabase,
}

impl Api {
    async fn create() -> Self {
        let db = TestDatabase::create().await;
        let client = db.client().await;
        let database = db.database();
        let account = database
            .register_account_with_starting_state(account_input("Commander", "one@example.com"))
            .await
            .unwrap();
        let planet = database
            .gameplay_planets_for_user(&account.id)
            .await
            .unwrap()
            .remove(0)
            .id;
        client
            .batch_execute(
                "UPDATE planets SET metal = 1000000, crystal = 1000000, deuterium = 1000000,
                        shipyard = 2, research_lab = 1;",
            )
            .await
            .unwrap();
        Self {
            app: build_router_with_dependencies(
                "gameplay-test",
                Some(database.clone()),
                AccountRepository::from_environment(Some(database.clone())),
            ),
            token: token(&database, &account).await,
            client,
            planet,
            _db: db,
        }
    }

    async fn send(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let path = path.replace(":planet", &self.planet);
        let response = self
            .app
            .clone()
            .oneshot(request(method, &path, &self.token, body))
            .await
            .unwrap();
        (response.status(), json_body(response).await)
    }

    async fn data(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (status, body) = self.send(method, path, body).await;
        assert_eq!(status, StatusCode::OK, "{method} {path}: {body}");
        body["data"].clone()
    }

    /// The refusal of a request that conflicts with the state of the game.
    async fn conflict(&self, path: &str, body: Option<Value>) -> String {
        let (status, body) = self.send("POST", path, body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{path}: {body}");
        body["error"].as_str().unwrap().to_string()
    }

    async fn set(&self, key: &str, value: &str) {
        let updated = self
            .client
            .execute(
                "UPDATE config_parameters SET current_value = $2 WHERE parameter_key = $1",
                &[&key, &value],
            )
            .await
            .unwrap();
        assert_eq!(updated, 1, "{key}");
    }
}

fn number(value: &Value, key: &str) -> i64 {
    value[key]
        .as_i64()
        .unwrap_or_else(|| panic!("{key} in {value}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn saved_prices_and_times_apply_to_quotes_and_orders() {
    let api = Api::create().await;
    let build = json!({"buildingType": "roboticsFactory"});
    let building = || {
        api.data(
            "POST",
            "/api/planets/:planet/build-quote",
            Some(build.clone()),
        )
    };
    let research = || api.data("POST", "/api/research/energyTechnology/cost", None);
    let (old_building, old_research) = (building().await, research().await);
    for key in [
        "buildings.cost_multiplier",
        "buildings.time_multiplier",
        "research.cost_multiplier",
        "research.time_multiplier",
    ] {
        api.set(key, "2.0").await;
        let (new_building, new_research) = (building().await, research().await);
        let first = &new_research["levels"][1];
        assert_eq!(first["cost"]["crystal"], new_research["crystal"]);
        assert_eq!(first["cost"]["deuterium"], new_research["deuterium"]);
        assert_eq!(first["seconds"], new_research["timeSeconds"]);
        for (field, kind) in [
            ("metal", "cost_multiplier"),
            ("crystal", "cost_multiplier"),
            ("deuterium", "cost_multiplier"),
            ("timeSeconds", "time_multiplier"),
        ] {
            for (prefix, old, new) in [
                ("buildings", &old_building, &new_building),
                ("research", &old_research, &new_research),
            ] {
                let factor = if key == format!("{prefix}.{kind}") {
                    2
                } else {
                    1
                };
                let (old, new) = (number(old, field), number(new, field));
                assert!((new - old * factor).abs() <= 1, "{key} {prefix} {field}");
            }
        }
        api.set(key, "1.0").await;
    }

    // What is charged and queued is what was quoted.
    api.set("buildings.cost_multiplier", "0.5").await;
    api.set("buildings.time_multiplier", "3").await;
    let quote = building().await;
    let catalogue = api
        .data("GET", "/api/planets/:planet/buildings", None)
        .await;
    let factory = catalogue
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["buildingType"] == "roboticsFactory")
        .unwrap();
    assert_eq!(factory["levels"].as_array().unwrap().len(), 6);
    let first = &factory["levels"][1];
    for resource in ["metal", "crystal", "deuterium"] {
        assert_eq!(first["cost"][resource], quote[resource]);
    }
    assert_eq!(first["seconds"], quote["timeSeconds"]);
    assert_eq!(first["effects"]["speedMultiplier"], 2.0);
    let order = api
        .data("POST", "/api/planets/:planet/build", Some(build.clone()))
        .await;
    assert_eq!(
        number(&order, "finishesInSeconds"),
        number(&quote, "timeSeconds")
    );
    let planet = api.data("GET", "/api/planets/:planet", None).await;
    assert_eq!(number(&planet, "metal"), 1_000_000 - 200);
    // The next order is for the level after the queued one.
    assert_eq!(number(&building().await, "nextLevel"), 2);
    api.set("buildings.max_queue_size", "1").await;
    let refusal = api
        .conflict("/api/planets/:planet/build", Some(build))
        .await;
    assert!(refusal.contains("at most 1"), "{refusal}");
    api.set("ships.max_units_per_order", "7").await;
    let options = api
        .send(
            "POST",
            "/api/shipyard/build",
            Some(json!({"planetId": api.planet, "shipType": "rocketLauncher", "count": 8})),
        )
        .await;
    assert_eq!(options.0, StatusCode::BAD_REQUEST, "{}", options.1);
    assert!(options.1["error"].as_str().unwrap().contains('7'));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_planet_refuses_buildings_and_shows_its_fields() {
    let api = Api::create().await;
    api.client
        .batch_execute(
            "UPDATE planets SET metal_mine = 160, robotics_factory = 10, nanite_factory = 1,
                    fields_base = 173;
             UPDATE research SET energy_technology = 12, computer_technology = 10;",
        )
        .await
        .unwrap();
    // 174 levels on 173 fields.
    let planet = api.data("GET", "/api/planets/:planet", None).await;
    assert_eq!(number(&planet, "fieldsUsed"), 174);
    assert_eq!(number(&planet, "fieldsMax"), 173);
    assert_eq!(number(&planet, "diameter"), 12_767);
    assert_eq!(
        number(&planet, "temperatureMax") - number(&planet, "temperatureMin"),
        40
    );
    assert_eq!(
        planet["visualVersion"],
        format!(
            "game-planet-visuals@0.1.0+globe.{}",
            game_planet_visuals::GLOBE_RENDERER_VERSION
        )
    );
    let build = |kind: &str| Some(json!({ "buildingType": kind }));
    let refusal = api
        .conflict("/api/planets/:planet/build", build("shipyard"))
        .await;
    assert!(refusal.contains("terraformer"), "{refusal}");
    let catalog = api
        .data("GET", "/api/planets/:planet/buildings", None)
        .await;
    for item in catalog.as_array().unwrap() {
        let levels = item["levels"].as_array().unwrap();
        assert_eq!(levels[0]["cost"]["metal"], 0);
        assert_eq!(levels[0]["seconds"], 0);
        assert!(levels[1]["seconds"].as_i64().unwrap() > 0);
        if item["buildingType"] == "metalMine" {
            assert_eq!(levels[0]["effects"]["metalPerHour"], 0.0);
            assert!(levels[1]["effects"]["metalPerHour"].as_f64().unwrap() > 0.0);
            assert_eq!(levels[1]["cost"]["metal"], 60);
            assert_eq!(levels[1]["effects"]["energyDemand"], 11.0);
        }
        if item["buildingType"] == "fusionReactor" {
            assert!(levels[1]["effects"]["energySupply"].as_f64().unwrap() > 0.0);
            assert!(levels[1]["effects"]["fusionFuelPerHour"].as_f64().unwrap() > 0.0);
        }
        if item["buildingType"] == "shipyard" {
            assert_eq!(item["unavailableReason"], refusal.as_str());
        }
        if item["buildingType"] == "terraformer" {
            assert_eq!(item["available"], true, "{item}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vacation_schedule_can_be_replaced_and_cleared_without_changing_protection() {
    let api = Api::create().await;
    let read = "/api/account/vacation";
    let schedule = "/api/account/vacation/schedule";
    let begin = "/api/account/vacation/start";
    let now: i64 = api
        .client
        .query_one("SELECT EXTRACT(EPOCH FROM now())::BIGINT", &[])
        .await
        .unwrap()
        .get(0);
    let start = now + 3600;
    let end = start + 172_800;
    let empty = api.data("GET", read, None).await;
    assert_eq!(empty["enabled"], true);
    assert_eq!(empty.get("scheduledStartAt"), Some(&Value::Null));
    assert_eq!(empty.get("scheduledEndAt"), Some(&Value::Null));
    assert_eq!(empty["scheduleBlocked"], false);

    let state = api
        .data("PUT", schedule, Some(json!({"startAt":start})))
        .await;
    assert_eq!(state["scheduledStartAt"], start);
    assert_eq!(state["scheduledEndAt"], Value::Null);
    assert_eq!(state["active"], false);
    let planned = api
        .data("PUT", schedule, Some(json!({"startAt":start,"endAt":end})))
        .await;
    assert_eq!(planned["scheduledStartAt"], start);
    assert_eq!(planned["scheduledEndAt"], end);
    assert_eq!(planned["active"], false);

    for input in [
        json!({}),
        json!({"startAt": null}),
        json!({"endAt":end}),
        json!({"startAt":"tomorrow"}),
        json!({"startAt":start,"userId":"someone_else"}),
        json!({"startAt":now-60}),
        json!({"startAt":start,"endAt":end-1}),
        json!({"startAt":i64::MAX}),
    ] {
        let (status, error) = api.send("PUT", schedule, Some(input)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
        assert_eq!(error["code"], "invalid_vacation_schedule");
    }
    assert_eq!(api.data("GET", read, None).await, planned);
    // A scheduled start blocked by a fleet can still be cancelled.
    api.client
        .batch_execute("UPDATE users SET vacation_schedule_blocked = TRUE")
        .await
        .unwrap();
    let blocked = api.data("GET", read, None).await;
    assert_eq!(blocked["scheduleBlocked"], true);
    assert_eq!(blocked["active"], false);
    assert_eq!(blocked["scheduledStartAt"], start);
    let clear = json!({"startAt": null, "endAt": null});
    assert_eq!(api.data("PUT", schedule, Some(clear.clone())).await, empty);
    for input in [
        json!({"endAt":now+60}),
        json!({"startAt":start}),
        json!({"endAt":"bad"}),
        json!([]),
    ] {
        let (status, error) = api.send("POST", begin, Some(input)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
        assert_eq!(error["code"], "invalid_vacation_schedule");
    }
    assert_eq!(api.data("GET", read, None).await, empty);
    let active = api.data("POST", begin, Some(json!({"endAt":end}))).await;
    assert_eq!(active["active"], true);
    assert_eq!(active["scheduledStartAt"], Value::Null);
    assert_eq!(active["scheduledEndAt"], end);
    let (status, error) = api
        .send("PUT", schedule, Some(json!({"startAt":start})))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "invalid_vacation_schedule");
    let later = api
        .data("PUT", schedule, Some(json!({"endAt":end+3600})))
        .await;
    assert_eq!(later["scheduledEndAt"], end + 3600);
    assert_eq!(later["startedAt"], active["startedAt"]);
    let indefinite = api.data("PUT", schedule, Some(clear)).await;
    assert_eq!(indefinite["active"], true);
    assert_eq!(indefinite["scheduledEndAt"], Value::Null);
    assert_eq!(api.data("GET", read, None).await, indefinite);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vacation_disabled_blocks_both_start_paths_and_keeps_cancellation() {
    let api = Api::create().await;
    api.client.batch_execute("UPDATE config_parameters SET current_value='false' WHERE parameter_key='vacation.enabled'").await.unwrap();
    let state = api.data("GET", "/api/account/vacation", None).await;
    assert_eq!(state["enabled"], false);
    let schedule = "/api/account/vacation/schedule";
    for (method, path, input) in [
        ("POST", "/api/account/vacation/start", None),
        ("PUT", schedule, Some(json!({"startAt":2_000_000_000}))),
    ] {
        let (status, error) = api.send(method, path, input).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(error["code"], "vacation_disabled");
    }
    let clear = json!({"startAt":null,"endAt":null});
    assert_eq!(api.data("PUT", schedule, Some(clear)).await, state);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vacation_is_switched_through_the_routes() {
    let api = Api::create().await;
    let state = api.data("GET", "/api/account/vacation", None).await;
    assert_eq!(state["active"], false);
    assert_eq!(state["attackWindowMinutes"], 60);
    assert_eq!(state["maxPendingMinutes"], 360);
    assert_eq!(state["incomingAttack"], false);
    assert!(state["pendingReason"].is_null() && state["pendingUntil"].is_null());
    let (status, _) = api.send("POST", "/api/account/vacation/start", None).await;
    assert_eq!(status, StatusCode::OK);
    let state = api.data("GET", "/api/account/vacation", None).await;
    assert_eq!(state["active"], true);
    let length = number(&state, "earliestEndAt") - number(&state, "startedAt");
    assert!((172_800..=172_801).contains(&length));
    for (path, body) in [
        ("/api/account/vacation/start", None),
        (
            "/api/planets/:planet/build",
            Some(json!({"buildingType": "metalMine"})),
        ),
        (
            "/api/research/start",
            Some(json!({"technologyType": "energyTechnology"})),
        ),
        (
            "/api/shipyard/build",
            Some(json!({"planetId": api.planet, "shipType": "rocketLauncher", "count": 1})),
        ),
    ] {
        let refusal = api.conflict(path, body).await.to_lowercase();
        assert!(refusal.contains("vacation"), "{path}: {refusal}");
    }
    let refusal = api.conflict("/api/account/vacation/end", None).await;
    assert!(refusal.contains("48 hours") && refusal.contains(" UTC"));
    let resources = api
        .data("GET", "/api/planets/:planet/resources", None)
        .await;
    assert_eq!(resources["onVacation"], true);
    assert_eq!(resources["productionPerHour"]["metal"], 0);
    api.client
        .batch_execute("UPDATE users SET vacation_started_at = now() - INTERVAL '49 hours'")
        .await
        .unwrap();
    let state = api.data("POST", "/api/account/vacation/end", None).await;
    assert_eq!(state["active"], false);
    let resources = api
        .data("GET", "/api/planets/:planet/resources", None)
        .await;
    assert_eq!(resources["productionPerHour"]["metal"], 30);
    assert_eq!(resources["productionBreakdown"]["baseMetalPerHour"], 30);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn all_research_costs_together_are_those_of_each_technology_alone() {
    let api = Api::create().await;
    api.client
        .batch_execute("UPDATE research SET computer_technology = 2")
        .await
        .unwrap();
    let levels = api.data("GET", "/api/research", None).await;
    let together = api.data("GET", "/api/research/costs", None).await;
    let (levels, together) = (levels.as_array().unwrap(), together.as_array().unwrap());
    assert_eq!(levels.len(), together.len());
    let mut kinds = [0, 0];
    for (level, cost) in levels.iter().zip(together) {
        let id = level["techId"].as_str().unwrap();
        assert_eq!(cost["techId"], id);
        let comparison = cost["levels"].as_array().unwrap();
        let current = number(level, "level") as usize;
        assert_eq!(comparison.len(), current + 6, "{id}");
        let technology = game_economy::Technology::parse(id).unwrap();
        for (index, row) in comparison.iter().enumerate() {
            assert_eq!(row["level"], index);
            assert_eq!(row["effects"], json!({}));
            if index == 0 {
                assert_eq!(row["seconds"], 0);
                assert_eq!(row["cost"], json!(game_economy::Cost::default()));
            } else {
                let price = technology.cost(index as i32).unwrap();
                assert_eq!(row["cost"], json!(price), "{id} level {index}");
                assert!(number(row, "seconds") >= 1);
            }
        }
        if technology == game_economy::Technology::GravitonTechnology {
            assert!(cost["code"].is_string());
            assert_eq!(comparison[2]["cost"]["energy"], 900_000);
            assert_eq!(comparison[2]["seconds"], 1);
        }
        let path = format!("/api/research/{id}/cost");
        let (status, alone) = api.send("POST", &path, None).await;
        if status == StatusCode::OK {
            assert_eq!(*cost, alone["data"], "{id}");
            let next = &comparison[current + 1];
            assert_eq!(next["level"], cost["nextLevel"]);
            assert_eq!(next["seconds"], cost["timeSeconds"]);
            assert_eq!(next["cost"]["energy"], cost["energyRequired"]);
            for key in ["metal", "crystal", "deuterium"] {
                assert_eq!(next["cost"][key], cost[key]);
            }
            kinds[0] += 1;
        } else {
            assert_eq!(cost["code"], alone["code"], "{id}");
            assert_eq!(cost["error"], alone["error"], "{id}");
            assert!(cost["code"].is_string(), "{id}: {cost}");
            kinds[1] += 1;
        }
    }
    assert!(kinds[0] > 0 && kinds[1] > 0, "both kinds: {kinds:?}");

    // Older, representable prices remain visible when the next order would
    // exceed the duration limit. The refusal must not poison the whole batch.
    api.client
        .batch_execute("UPDATE research SET energy_technology = 30")
        .await
        .unwrap();
    let costs = api.data("GET", "/api/research/costs", None).await;
    let costs = costs.as_array().unwrap();
    assert_eq!(costs.len(), together.len());
    let energy = costs
        .iter()
        .find(|row| row["techId"] == "energy_technology")
        .unwrap();
    assert!(energy["code"].is_string());
    let rows = energy["levels"].as_array().unwrap();
    assert!((2..31).contains(&rows.len()));
    assert_eq!(rows[1]["cost"]["crystal"], 800);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_tech_tree_agrees_with_the_order_check() {
    let api = Api::create().await;
    let tree = api.data("GET", "/api/research/tech-tree", None).await;
    assert_eq!(tree["planetId"], api.planet.as_str());
    let nodes = tree["nodes"].as_array().unwrap();
    let met = |id: &str, kind: &str| {
        let node = nodes
            .iter()
            .find(|node| node["id"] == id && node["kind"] == kind)
            .unwrap_or_else(|| panic!("{id}"));
        node["requirements"]
            .as_array()
            .unwrap()
            .iter()
            .all(|requirement| requirement["met"] == true)
    };
    let catalog = api
        .data("GET", "/api/planets/:planet/buildings", None)
        .await;
    for item in catalog.as_array().unwrap() {
        let id = item["buildingType"].as_str().unwrap();
        // The planet can pay for everything that needs no energy.
        let reason = item["unavailableReason"].as_str().unwrap_or_default();
        assert_eq!(
            met(id, "building"),
            !reason.contains("Missing prerequisite"),
            "{id}: {reason}"
        );
    }
    let laser = nodes
        .iter()
        .find(|node| node["id"] == "laserTechnology")
        .unwrap();
    assert_eq!(laser["level"], 0);
    assert!(laser["requirements"]
        .as_array()
        .unwrap()
        .iter()
        .any(|requirement| requirement["id"] == "energyTechnology" && requirement["met"] == false));
    let (status, _) = api
        .send("GET", "/api/research/tech-tree?planetId=999", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// ECO-013 to ECO-017: a way out that is followed does end the shortage, for the
/// price and at the output that were promised.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shortage_of_energy_is_explained_with_its_ways_out() {
    let api = Api::create().await;
    api.client
        .batch_execute(
            "UPDATE planets SET metal_mine = 12, crystal_mine = 10, deuterium_synthesizer = 8,
                solar_plant = 8, fusion_reactor = 0, solar_satellite = 0, robotics_factory = 4,
                shipyard = 0, metal = 900000, crystal = 900000, deuterium = 900000,
                last_resource_update = clock_timestamp()",
        )
        .await
        .unwrap();
    let energy = "/api/planets/:planet/energy";
    let resources = "/api/planets/:planet/resources";
    let before = api.data("GET", resources, None).await;
    assert!(number(&before["energy"], "net") < 0);
    let factor = before["productionFactor"].as_f64().unwrap();
    let outlook = api.data("GET", energy, None).await;
    assert_eq!(outlook["net"], before["energy"]["net"]);
    // Real output and loss together are the full output.
    for (index, name) in ["metal", "crystal", "deuterium"].iter().enumerate() {
        let mine = &outlook["mines"][index];
        let (now, full) = (
            mine["perHour"].as_f64().unwrap(),
            mine["fullPerHour"].as_f64().unwrap(),
        );
        assert!((now - full * factor).abs() < 1e-6, "{mine}");
        assert_eq!(
            number(&before["lostToEnergy"], name),
            (full - now).round() as i64
        );
    }
    // Neither a shipyard nor the technology for a reactor is there.
    let ways = outlook["ways"].as_array().unwrap();
    assert_eq!(ways.len(), 1, "{ways:?}");
    assert_eq!(ways[0]["item"], "solar_plant");
    let level = number(&ways[0], "level") as i32;
    for (built, enough) in [(level - 1, false), (level, true)] {
        api.client
            .execute("UPDATE planets SET solar_plant = $1", &[&built])
            .await
            .unwrap();
        let after = api.data("GET", resources, None).await;
        assert_eq!(number(&after["energy"], "net") >= 0, enough, "{built}");
    }
    let outlook = api.data("GET", energy, None).await;
    assert_eq!(outlook["ways"], json!([]));

    // The next level of a mine brings what was said.
    let mine = &outlook["nextLevels"][0];
    assert_eq!(
        (&mine["building"], &mine["level"]),
        (&json!("metal_mine"), &json!(13))
    );
    let per_hour = |answer: &Value| answer["forecast"]["perHour"]["metal"].as_f64().unwrap();
    let before = api.data("GET", resources, None).await;
    api.client
        .batch_execute("UPDATE planets SET metal_mine = 13")
        .await
        .unwrap();
    let after = api.data("GET", resources, None).await;
    assert_eq!(after["energy"]["net"], mine["net"]);
    let gain = per_hour(&after) - per_hour(&before);
    assert!((gain - mine["gain"].as_f64().unwrap()).abs() < 1e-6);

    api.send("POST", "/api/account/vacation/start", None).await;
    let outlook = api.data("GET", energy, None).await;
    assert_eq!(outlook["ways"], json!([]));
    assert_eq!(outlook["nextLevels"], json!([]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ships_are_claimed_from_the_space_dock() {
    let api = Api::create().await;
    let refusal = api
        .conflict("/api/planets/:planet/space-dock/claim", None)
        .await;
    assert!(refusal.contains("no ships"), "{refusal}");
    api.client
        .batch_execute(
            "UPDATE planets SET space_dock = 1;
             INSERT INTO space_dock_wrecks (planet_id, user_id, ships, expires_at)
             SELECT id, user_id, '{\"light_fighter\": 4}', now() + INTERVAL '1 hour' FROM planets;",
        )
        .await
        .unwrap();
    let dock = api
        .data("GET", "/api/planets/:planet/space-dock", None)
        .await;
    assert_eq!(dock["level"], 1);
    assert_eq!(dock["ships"]["lightFighter"], 4);
    let claimed = api
        .data("POST", "/api/planets/:planet/space-dock/claim", None)
        .await;
    assert_eq!(claimed["ships"]["lightFighter"], 4);
    let count = api
        .client
        .query_one("SELECT light_fighter::BIGINT FROM planets", &[])
        .await
        .unwrap();
    assert_eq!(count.get::<_, i64>(0), 4);
}

/// Every type a planet can get is one the renderer knows, and draws as the
/// family that is stored.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stored_planet_types_are_those_of_the_renderer() {
    use game_planet_visuals::{GlobeFamily, PlanetVisualProfile, ProfileSeedInput, WorldKind};

    let db = TestDatabase::create().await;
    let rows = db
        .client()
        .await
        .query(
            "SELECT traits.archetype, traits.family, traits.seed
             FROM generate_series(1, 300) AS planet_id, generate_series(1, 15) AS place,
                  planet_traits(1, planet_id, 1, 1, place, FALSE) AS traits",
            &[],
        )
        .await
        .unwrap();
    let archetypes = rows
        .iter()
        .map(|row| row.get::<_, String>("archetype"))
        .collect::<std::collections::BTreeSet<_>>();
    assert!(archetypes.len() >= 30, "{archetypes:?}");
    let known = game_planet_visuals::known_planet_archetype_keys().collect::<Vec<_>>();
    for row in rows {
        let archetype = row.get::<_, String>("archetype");
        assert!(known.contains(&archetype.as_str()), "{archetype}");
        let seed = u64::try_from(row.get::<_, i64>("seed")).unwrap();
        let profile = PlanetVisualProfile::from_seed_input(
            ProfileSeedInput::new(seed).with_archetype_key(archetype.clone()),
        );
        let family = GlobeFamily::of(&profile);
        assert_eq!(family.key(), row.get::<_, String>("family"), "{archetype}");
        // The name that a player reads fits the picture (IMG-037).
        let kind = WorldKind::of(&archetype).unwrap();
        let named_apart = match archetype.as_str() {
            "catalog.archetype.swamp-jungle" => Some(WorldKind::Jungle),
            "catalog.archetype.low-water" => Some(WorldKind::Steppe),
            "catalog.archetype.ice-age" => Some(WorldKind::Tundra),
            _ => None,
        };
        let wanted = named_apart.unwrap_or(WorldKind::of_family(family));
        assert_eq!(kind, wanted, "{archetype}");
        assert_ne!(kind, WorldKind::Moon, "{archetype}: no planet is a moon");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scrap_merchant_is_opt_in_atomic_and_uses_owned_units_and_real_storage() {
    let api = Api::create().await;
    let route = "/api/planets/:planet/scrap";
    let quote = "/api/planets/:planet/scrap/quote";
    let input = json!({"unit":"solar_satellite","quantity":2});
    let order = json!({"unit":"solar_satellite","quantity":2,"percent":35,"expectedOwned":3,"commandId":"scrap-1"});
    assert_eq!(api.data("GET", route, None).await["percent"], 0);
    assert_eq!(
        api.conflict(route, Some(order.clone())).await,
        "scrap_disabled"
    );
    api.set("gameplay.scrap_enabled", "true").await;
    api.client
        .batch_execute("UPDATE planets SET solar_satellite=3,rocket_launcher=1")
        .await
        .unwrap();
    assert_eq!(
        api.data("POST", quote, Some(input.clone())).await["fits"],
        false
    );
    assert_eq!(
        api.conflict(route, Some(order.clone())).await,
        "scrap_storage"
    );
    api.client
        .batch_execute("UPDATE planets SET metal=10,crystal=20,deuterium=30")
        .await
        .unwrap();
    let before = api
        .client
        .query_one("SELECT xmin::text FROM planets", &[])
        .await
        .unwrap()
        .get::<_, String>(0);
    let price = api.data("POST", quote, Some(input)).await;
    assert_eq!(
        price["refund"],
        json!({"metal":0,"crystal":1400,"deuterium":350})
    );
    assert_eq!(price["fits"], true);
    assert_eq!(
        api.client
            .query_one("SELECT xmin::text FROM planets", &[])
            .await
            .unwrap()
            .get::<_, String>(0),
        before
    );
    assert_eq!(
        api.send(
            "POST",
            route,
            Some(json!({"unit":"solar_satellite","quantity":2}))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    for (unit, n) in [
        ("interplanetary_missile", 1),
        ("light_fighter", 0),
        ("solar_satellite", -1),
    ] {
        assert_eq!(
            api.send("POST", quote, Some(json!({"unit":unit,"quantity":n})))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }
    let mut stale = order.clone();
    stale["expectedOwned"] = json!(4);
    assert_eq!(api.conflict(route, Some(stale)).await, "scrap_changed");
    let (a, b) = tokio::join!(
        api.data("POST", route, Some(order.clone())),
        api.data("POST", route, Some(order))
    );
    assert_eq!(a, b);
    let row = api
        .client
        .query_one(
            "SELECT solar_satellite::BIGINT,crystal::BIGINT,deuterium::BIGINT FROM planets",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(
        (
            row.get::<_, i64>(0),
            row.get::<_, i64>(1),
            row.get::<_, i64>(2)
        ),
        (1, 1420, 380)
    );
    api.client.batch_execute("UPDATE universes SET game_settings = game_settings || '{\"gameplay.scrap_percent\":\"20\"}'::jsonb WHERE id=1").await.unwrap();
    let mut defence = json!({"unit":"rocket_launcher","quantity":1,"percent":35,"expectedOwned":1,"commandId":"scrap-2"});
    assert_eq!(
        api.conflict(route, Some(defence.clone())).await,
        "scrap_changed"
    );
    defence["percent"] = json!(20);
    assert_eq!(
        api.data("POST", route, Some(defence)).await["refund"]["metal"],
        400
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn demolition_requires_an_explicit_level_and_obeys_the_admin_switch() {
    let api = Api::create().await;
    api.client
        .batch_execute("UPDATE planets SET metal_mine = 3, robotics_factory = 2")
        .await
        .unwrap();
    let route = "/api/planets/:planet/demolish";
    let payload = json!({"buildingType":"metalMine","expectedLevel":3,"commandId":"demo-route-1"});
    api.set("buildings.max_queue_size", "4").await;
    api.set("buildings.demolition_enabled", "false").await;
    let catalog = api
        .data("GET", "/api/planets/:planet/buildings", None)
        .await;
    assert_eq!(catalog[0]["queueLimit"], 4);
    assert_eq!(catalog[0]["queueBonus"], 0);
    assert_eq!(catalog[0]["demolitionEnabled"], false);
    assert_eq!(
        api.conflict(route, Some(payload.clone())).await,
        "demolition_disabled"
    );
    api.set("buildings.demolition_enabled", "true").await;
    let catalog = api
        .data("GET", "/api/planets/:planet/buildings", None)
        .await;
    assert_eq!(catalog[0]["demolitionEnabled"], true);
    assert_eq!(catalog[0]["demolitionBusy"], false);
    let seconds = catalog[0]["demolitionSeconds"].as_i64().unwrap();
    assert!(seconds >= 30);
    let invalid = json!({"buildingType":"metalMine","commandId":"missing-level"});
    assert_eq!(
        api.send("POST", route, Some(invalid)).await.0,
        StatusCode::BAD_REQUEST
    );
    let mut id = None;
    for _ in 0..2 {
        let reply = api.data("POST", route, Some(payload.clone())).await;
        assert_eq!(reply["level"], 2);
        assert_eq!(reply["isDemolition"], true);
        let queue_id = reply["queueId"].as_str().unwrap().to_owned();
        assert!(!queue_id.is_empty());
        assert_eq!(id.get_or_insert(queue_id.clone()), &queue_id);
    }
    let queue = api
        .data("GET", "/api/planets/:planet/build-queue", None)
        .await;
    assert_eq!(queue[0]["isDemolition"], true);
    assert_eq!(queue[0]["levelTarget"], 2);
    let catalog = api
        .data("GET", "/api/planets/:planet/buildings", None)
        .await;
    assert_eq!(catalog[0]["currentLevel"], 3);
    assert_eq!(catalog[0]["demolitionBusy"], true);
    assert_eq!(catalog[0]["demolitionSeconds"], seconds);
    let stale = json!({"buildingType":"metalMine","expectedLevel":3,"commandId":"demo-route-2"});
    api.conflict(route, Some(stale)).await;
}

#[tokio::test]
async fn production_preview_validates_balances_and_never_saves() {
    let api = Api::create().await;
    api.client
        .batch_execute(
            "UPDATE planets SET metal_mine=10,crystal_mine=5,deuterium_synthesizer=5,solar_plant=5",
        )
        .await
        .unwrap();
    let route = "/api/planets/:planet/production-preview";
    let save = "/api/planets/:planet/production-settings";
    let mut input = json!({
        "metalMine": 90, "crystalMine": 80, "deuteriumSynthesizer": 70,
        "solarPlant": 60, "fusionReactor": 50, "solarSatellite": 40
    });
    let mut unsigned = request(
        "POST",
        &route.replace(":planet", &api.planet),
        "",
        Some(input.clone()),
    );
    unsigned.headers_mut().remove(header::AUTHORIZATION);
    let response = api.app.clone().oneshot(unsigned).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let snapshot = "SELECT xmin::text, (SELECT count(*) FROM gameplay_commands) FROM planets";
    let before = api.client.query_one(snapshot, &[]).await.unwrap();
    assert_eq!(
        api.send("POST", route, Some(input.clone())).await.0,
        StatusCode::BAD_REQUEST
    );
    let expected = input.clone();
    input["autoBalance"] = json!(false);
    let mut ambiguous = input.clone();
    ambiguous["commandId"] = json!("ambiguous");
    assert_eq!(
        api.send("POST", save, Some(ambiguous)).await.0,
        StatusCode::BAD_REQUEST
    );
    for (name, value) in [
        ("commandId", json!("must-never-save")),
        ("autoBalance", json!("false")),
        ("metalMine", json!(55)),
        ("solarPlant", json!(110)),
        ("solarSatellite", json!(null)),
    ] {
        let mut bad = input.clone();
        bad[name] = value;
        assert_eq!(
            api.send("POST", route, Some(bad)).await.0,
            StatusCode::BAD_REQUEST,
            "{name}"
        );
    }
    let raw = api.data("POST", route, Some(input.clone())).await;
    assert_eq!(raw["settings"], expected);
    assert!(number(&raw["energy"], "net") < 0);
    assert_eq!(
        raw["energy"]["sources"],
        json!({"solarPlant":96,"solarSatellite":0,"fusionReactor":0})
    );
    input["autoBalance"] = json!(true);
    let preview = api.data("POST", route, Some(input)).await;
    assert!(number(&preview["energy"], "net") >= 0);
    for source in ["solarPlant", "solarSatellite", "fusionReactor"] {
        assert_eq!(preview["settings"][source], expected[source]);
    }
    let after = api.client.query_one(snapshot, &[]).await.unwrap();
    assert_eq!(before.get::<_, String>(0), after.get::<_, String>(0));
    assert_eq!(before.get::<_, i64>(1), after.get::<_, i64>(1));
    let mut chosen = preview["settings"].clone();
    chosen["commandId"] = json!("apply-preview");
    assert_eq!(
        api.data("POST", save, Some(chosen)).await,
        preview["settings"]
    );
    let actual = api
        .data("GET", "/api/planets/:planet/resources", None)
        .await;
    assert_eq!(actual["energy"], preview["energy"]);
    assert_eq!(actual["productionPerHour"], preview["productionPerHour"]);
}

#[tokio::test]
async fn production_percentages_reduce_energy_use_and_persist() {
    let api = Api::create().await;
    api.client.batch_execute("UPDATE planets SET metal_mine=10,crystal_mine=0,deuterium_synthesizer=0,solar_plant=12").await.unwrap();
    let route = "/api/planets/:planet/production-settings";
    let resources = "/api/planets/:planet/resources";
    let before = api.data("GET", resources, None).await;
    let mut rates = api.data("GET", route, None).await;
    assert_eq!(rates.as_object().unwrap().len(), 6);
    assert!(rates.as_object().unwrap().values().all(|v| v == 100));
    rates["commandId"] = json!("mine-throttle");
    rates["metalMine"] = json!(55);
    assert_eq!(
        api.send("POST", route, Some(rates.clone())).await.0,
        StatusCode::BAD_REQUEST
    );
    rates["metalMine"] = json!(50);
    for _ in 0..2 {
        assert_eq!(
            api.data("POST", route, Some(rates.clone())).await["metalMine"],
            50
        );
    }
    assert_eq!(api.data("GET", route, None).await["metalMine"], 50);
    let after = api.data("GET", resources, None).await;
    assert!(number(&after["energy"], "net") > number(&before["energy"], "net"));
    assert!(
        number(&after["productionPerHour"], "metal")
            < number(&before["productionPerHour"], "metal")
    );
}

#[tokio::test]
async fn building_queue_estimates_payment_and_failure_from_a_read_only_snapshot() {
    let api = Api::create().await;
    api.client
        .batch_execute(
            "UPDATE planets SET metal=500, crystal=500, deuterium=100,
                 solar_plant=8, metal_mine=0, crystal_mine=0, fusion_reactor=0,
                 deuterium_synthesizer=0, last_resource_update=now();
         INSERT INTO construction_queue (planet_id,building_type,level,start_time,end_time,
             metal_cost,crystal_cost,deuterium_cost,energy_required,status,paid)
         SELECT p.id,q.item,q.level,now(),now()+interval '1 hour',q.metal,10,q.fuel,q.energy,
                CASE WHEN n=1 THEN 'queued' ELSE 'waiting' END,n=1
           FROM planets p CROSS JOIN (VALUES
             (1,'metal_mine',1,400,80,0),
             (2,'crystal_mine',1,50,20,0),
             (3,'fusion_reactor',1,10,120,1000000),
             (4,'fusion_reactor',2,10,40,0),
             (5,'solar_plant',9,20,5,0)
           ) q(n,item,level,metal,fuel,energy) ORDER BY n",
        )
        .await
        .unwrap();
    let queue = api
        .data("GET", "/api/planets/:planet/build-queue", None)
        .await;
    let estimates = queue
        .as_array()
        .unwrap()
        .iter()
        .map(|row| &row["resourceEstimate"])
        .collect::<Vec<_>>();
    let [active, next, short, skipped, last] = estimates[..] else {
        panic!("{queue}")
    };
    assert_eq!(active["status"], "active");
    assert_eq!(active["completion"]["deuterium"], 100, "already paid");
    assert!(active["after"].is_null() && active["before"].is_null());
    assert_eq!(next["status"], "ready");
    assert_eq!(next["before"], active["completion"]);
    assert_eq!(next["after"]["deuterium"], 80);
    let metal = |stock: &Value| stock["metal"].as_i64().unwrap();
    assert_eq!(metal(&next["before"]) - metal(&next["after"]), 50);
    assert!(
        metal(&next["completion"]) - metal(&next["after"]) > metal(&active["completion"]) - 500,
        "finished mine produces: {queue}"
    );
    assert_eq!(short["status"], "short");
    assert_eq!(short["shortfall"]["deuterium"], 40);
    assert!(short["shortfall"]["energy"].as_i64().unwrap() > 0);
    assert!(short["completion"].is_null() && short["after"].is_null());
    assert_eq!(skipped["status"], "skipped");
    assert_eq!(last["startsInSeconds"], next["finishesInSeconds"]);
    assert_eq!(last["before"], next["completion"]);
    assert_eq!(last["completion"]["deuterium"], 75);
    let stored=api.client.query_one("SELECT metal::BIGINT, deuterium::BIGINT, (SELECT count(*) FROM construction_queue WHERE paid) FROM planets",&[]).await.unwrap();
    assert_eq!(
        (
            stored.get::<_, i64>(0),
            stored.get::<_, i64>(1),
            stored.get::<_, i64>(2)
        ),
        (500, 100, 1)
    );
}
