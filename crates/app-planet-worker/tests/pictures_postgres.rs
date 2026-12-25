//! From the look at a page to the finished picture: gateway, queue and worker
//! on PostgreSQL (IMG-007, IMG-009 to IMG-015).

#[path = "../../app-api-gateway/tests/support/signed_in.rs"]
mod signed_in;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::routes::build_router_with_dependencies;
use app_planet_worker::{status_router, Outcome, PlanetWorker, WorkerSettings, RENDERER_VERSION};
use axum::body::Body;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::Router;
use platform_db::{PictureKey, ShardConnection, ShardRouter};
use platform_testkit::{TestDatabase, TestServer};
use serde_json::Value;
use signed_in::{call, router, sign_in, Actor};
use tokio_postgres::Client;
use tower::ServiceExt;

fn worker(db: &TestDatabase) -> Arc<PlanetWorker> {
    PlanetWorker::new(
        db.database(),
        WorkerSettings {
            threads: 4,
            idle: Duration::from_millis(20),
            max_bytes: 64 * 1024 * 1024,
        },
    )
}

fn key(seed: i64) -> PictureKey {
    PictureKey {
        renderer_version: RENDERER_VERSION,
        image: "globe-128".to_string(),
        archetype: "mercury-like".to_string(),
        seed,
        phase: "day".to_string(),
        development: 0,
    }
}

struct Picture {
    status: StatusCode,
    headers: HeaderMap,
    bytes: Vec<u8>,
}

impl Picture {
    fn header(&self, name: &str) -> &str {
        self.headers[name].to_str().unwrap()
    }

    fn source(&self) -> &str {
        self.header("x-planet-image")
    }
}

/// Without a login, as an `<img>` of any page may do.
async fn fetch(app: &Router, uri: &str, accept: &str) -> Picture {
    let request = Request::get(uri)
        .header(header::ACCEPT, accept)
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    Picture {
        status: response.status(),
        headers: response.headers().clone(),
        bytes: hyper::body::to_bytes(response.into_body())
            .await
            .unwrap()
            .to_vec(),
    }
}

async fn data(app: &Router, uri: &str, actor: &Actor) -> Value {
    let (status, body) = call(app, "GET", uri, actor, None).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body["data"].clone()
}

/// Every picture address anywhere in an answer.
fn addresses(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().flat_map(addresses).collect(),
        Value::Object(fields) => fields
            .iter()
            .flat_map(|(name, value)| match value.as_str() {
                Some(text) if name.ends_with("Url") => vec![text.to_string()],
                _ => addresses(value),
            })
            .collect(),
        _ => Vec::new(),
    }
}

async fn count(client: &Client, condition: &str) -> i64 {
    client
        .query_one(
            &format!("SELECT COUNT(*) FROM planet_images WHERE {condition}"),
            &[],
        )
        .await
        .unwrap()
        .get(0)
}

async fn draw_all(worker: &PlanetWorker) -> usize {
    let mut drawn = 0;
    loop {
        match worker.draw_next().await.unwrap() {
            Outcome::Nothing => return drawn,
            Outcome::Drawn => drawn += 1,
            other => panic!("{other:?}"),
        }
    }
}

/// All planets into one system.
async fn gather(client: &Client) {
    client
        .batch_execute(
            "UPDATE planets SET galaxy = 1, system = 1, position = place.number
             FROM (SELECT id, ROW_NUMBER() OVER (ORDER BY id)::INTEGER AS number FROM planets)
               AS place
             WHERE place.id = planets.id",
        )
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_address_answers_first_with_a_stand_in_and_then_with_the_picture() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let bertil = sign_in(&db, "Bertil", "player").await;
    gather(&client).await;
    client
        .batch_execute(
            "INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields)
             SELECT id, user_id, universe_id, 'Moon', 6000, 1 FROM planets",
        )
        .await
        .unwrap();

    let planets = data(&app, "/api/planets", &ada).await;
    let planet_id = planets[0]["id"].as_str().unwrap().to_string();
    let moons = data(&app, "/api/moons", &ada).await;
    let galaxy = data(&app, "/api/galaxy/1/1", &ada).await;
    // Five sizes of the globe, its night, and eight banners (IMG-003).
    assert_eq!(addresses(&planets).len(), 14);
    assert_eq!(addresses(&moons).len(), 14);
    // Both the owner and the map use the same local hour. The detailed
    // scenery and construction information stay with the owner.
    let slot = galaxy["slots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|slot| slot["isOwn"] == true)
        .unwrap();
    for (own, public, first, last) in [
        (&planets[0], slot, 20, 30),
        (&moons[0], &slot["moon"], 36, 96),
    ] {
        let length = own["day"]["lengthSeconds"].as_u64().unwrap();
        assert!((first * 3600..=last * 3600).contains(&length));
        assert!(own["day"]["offsetSeconds"].as_u64().unwrap() < length);
        assert_eq!(own["day"], public["day"]);
        assert!(own["scenery"]["discRadius"].is_number());
    }
    for word in ["scenery", "buildings", "bannerUrl"] {
        assert!(!galaxy.to_string().contains(word), "{word}");
    }
    for size in [64, 256, 1024] {
        assert!(planets[0][format!("globe{size}Url")].is_string(), "{size}");
    }
    // Two planets and two moons, two sizes each.
    assert_eq!(addresses(&galaxy).len(), 8);
    // What everybody sees is the same for everybody, and for the owner.
    let seen = data(&app, "/api/galaxy/1/1", &bertil).await;
    assert_eq!(addresses(&galaxy), addresses(&seen));
    assert!(
        addresses(&planets).contains(&addresses(&galaxy)[0])
            || addresses(&planets).contains(&addresses(&galaxy)[1])
    );
    // Nothing about the seed.
    let seed: i64 = client
        .query_one(
            "SELECT visual_seed FROM planets WHERE user_id = $1",
            &[&bertil.id],
        )
        .await
        .unwrap()
        .get(0);
    assert!(!galaxy.to_string().contains(&seed.to_string()));
    assert!(galaxy["slots"][1].get("visualSeed").is_none());

    let live = "SELECT COUNT(*) FROM live_events";
    let live_before: i64 = client.query_one(live, &[]).await.unwrap().get(0);

    // The two of a planet that all pages show are ordered without a look.
    assert_eq!(count(&client, "content IS NULL").await, 4);
    let all = [&planets, &moons, &galaxy]
        .into_iter()
        .flat_map(addresses)
        .collect::<BTreeSet<_>>();
    for address in &all {
        let picture = fetch(&app, address, "image/webp,*/*").await;
        assert_eq!(picture.status, StatusCode::OK, "{address}");
        assert_eq!(picture.source(), "base", "{address}");
        assert_eq!(picture.header("cache-control"), "no-store");
        assert_eq!(&picture.bytes[8..12], b"WEBP");
    }
    assert_eq!(planets[0]["picturesPending"].as_array().unwrap().len(), 14);
    let ordered = count(&client, "TRUE").await;
    assert_eq!(ordered, all.len() as i64, "each picture is ordered once");

    assert_eq!(draw_all(&worker(&db)).await, all.len());
    let mut contents = BTreeSet::new();
    for address in &all {
        let picture = fetch(&app, address, "image/webp,*/*").await;
        assert_eq!(picture.source(), "own", "{address}");
        assert_eq!(
            picture.header("cache-control"),
            "public, max-age=31536000, immutable"
        );
        assert_eq!(picture.header("vary"), "accept");
        contents.insert(picture.bytes);
    }
    assert_eq!(contents.len(), all.len(), "no two pictures are alike");
    // Seen again, nothing is ordered or drawn.
    let planets = data(&app, "/api/planets", &ada).await;
    assert_eq!(planets[0]["picturesPending"], serde_json::json!([]));
    assert_eq!(count(&client, "content IS NULL").await, 0);
    assert_eq!(draw_all(&worker(&db)).await, 0);

    // No window is told: a page with a picture to come asks by itself.
    let live_after: i64 = client.query_one(live, &[]).await.unwrap().get(0);
    assert_eq!(live_after, live_before);

    // An old browser.
    let png = fetch(
        &app,
        planets[0]["iconUrl"].as_str().unwrap(),
        "image/png,image/*;q=0.8",
    )
    .await;
    assert_eq!(png.header("content-type"), "image/png");
    assert_eq!(&png.bytes[1..4], b"PNG");

    // A new name changes nothing; a visible step of construction does.
    let before = data(&app, &format!("/api/planets/{planet_id}"), &ada).await;
    client
        .execute(
            "UPDATE planets SET name = 'Elsewhere', metal_mine = 12 WHERE user_id = $1",
            &[&ada.id],
        )
        .await
        .unwrap();
    let after = data(&app, &format!("/api/planets/{planet_id}"), &ada).await;
    assert_eq!(before["iconUrl"], after["iconUrl"]);
    assert_ne!(before["bannerUrl"], after["bannerUrl"]);
    assert_eq!(count(&client, "content IS NULL").await, 1);
    let banner = fetch(&app, after["bannerUrl"].as_str().unwrap(), "*/*").await;
    assert_eq!(banner.source(), "earlier", "the planet as it looked before");
    assert_eq!(banner.header("cache-control"), "no-store");
    // Others cannot tell from the map that something was built.
    let seen = data(&app, "/api/galaxy/1/1", &bertil).await;
    assert_eq!(addresses(&galaxy), addresses(&seen));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_made_up_address_orders_nothing_and_a_page_can_ask_for_many() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let planets = data(&app, "/api/planets", &ada).await;
    let icon = planets[0]["iconUrl"].as_str().unwrap();
    client
        .batch_execute("DELETE FROM planet_images")
        .await
        .unwrap();

    let name = icon.rsplit('/').next().unwrap();
    let changed = format!(
        "{}{}",
        if name.starts_with('A') { 'B' } else { 'A' },
        &name[1..]
    );
    for bad in [
        changed.as_str(),
        "globe-4096.webp",
        "77.webp",
        "..%2f..%2fsecret",
        "x",
    ] {
        let picture = fetch(&app, &format!("/assets/planets/{bad}"), "*/*").await;
        assert_eq!(picture.status, StatusCode::NOT_FOUND, "{bad}");
        assert_eq!(picture.header("cache-control"), "no-store");
        let answer = data(&app, &format!("/api/planet-images?names={bad}"), &ada).await;
        assert_eq!(answer["drawn"], serde_json::json!([]));
    }
    assert_eq!(count(&client, "TRUE").await, 0);

    // The real one, asked for by a page that waits.
    let ask = format!("/api/planet-images?names={name},{changed}");
    assert_eq!(data(&app, &ask, &ada).await["drawn"], serde_json::json!([]));
    assert_eq!(count(&client, "content IS NULL").await, 1);
    assert_eq!(draw_all(&worker(&db)).await, 1);
    assert_eq!(
        data(&app, &ask, &ada).await["drawn"],
        serde_json::json!([name])
    );
    let many = vec![name; 41].join(",");
    let (status, _) = call(
        &app,
        "GET",
        &format!("/api/planet-images?names={many}"),
        &ada,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn several_workers_draw_every_picture_once() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let keys = (1..=12).map(key).collect::<Vec<_>>();
    let database = db.database();
    // Ordered twice, by two gateways at the same moment.
    let (first, second) = tokio::join!(
        database.order_planet_pictures(&keys, 1),
        database.order_planet_pictures(&keys, 1)
    );
    first.unwrap();
    second.unwrap();
    assert_eq!(count(&client, "TRUE").await, 12);
    let workers = [worker(&db), worker(&db), worker(&db)];
    let (a, b, c) = tokio::join!(
        draw_all(&workers[0]),
        draw_all(&workers[1]),
        draw_all(&workers[2])
    );
    assert_eq!(a + b + c, 12);
    assert_eq!(
        count(&client, "attempts = 1 AND content IS NOT NULL").await,
        12
    );
}

#[tokio::test]
async fn a_worker_that_dies_leaves_the_picture_to_another_and_cannot_come_back() {
    let db = TestDatabase::create().await;
    let (client, database) = (db.client().await, db.database());
    database.order_planet_pictures(&[key(1)], 0).await.unwrap();
    let dead = database
        .claim_planet_picture(RENDERER_VERSION)
        .await
        .unwrap()
        .unwrap();
    assert!(database
        .claim_planet_picture(RENDERER_VERSION)
        .await
        .unwrap()
        .is_none());
    assert!(database.keep_planet_picture(&dead).await.unwrap());
    client
        .batch_execute("UPDATE planet_images SET try_after = now() - INTERVAL '1 second'")
        .await
        .unwrap();
    let next = database
        .claim_planet_picture(RENDERER_VERSION)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next.attempts, 2);
    assert!(!database
        .finish_planet_picture(&dead, b"late")
        .await
        .unwrap());
    assert!(!database.keep_planet_picture(&dead).await.unwrap());
    assert!(!database.fail_planet_picture(&dead, "late").await.unwrap());
    assert_eq!(
        count(&client, "content IS NULL AND last_error IS NULL").await,
        1
    );
    // A worker that is told to stop gives its picture back at once.
    assert!(database.release_planet_picture(&next).await.unwrap());
    let again = database
        .claim_planet_picture(RENDERER_VERSION)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(again.attempts, 2);
    assert!(database
        .finish_planet_picture(&again, b"picture")
        .await
        .unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_picture_that_cannot_be_drawn_is_tried_later_and_shows_in_the_figures() {
    let db = TestDatabase::create().await;
    let (client, database) = (db.client().await, db.database());
    let unknown = PictureKey {
        archetype: "no-such-world".to_string(),
        ..key(1)
    };
    database.order_planet_pictures(&[unknown], 0).await.unwrap();
    let worker = worker(&db);
    for attempt in 1..=3 {
        assert_eq!(worker.draw_next().await.unwrap(), Outcome::Failed);
        // Not at once again, and others go on meanwhile.
        assert_eq!(worker.draw_next().await.unwrap(), Outcome::Nothing);
        database
            .order_planet_pictures(&[key(attempt)], 1)
            .await
            .unwrap();
        assert_eq!(worker.draw_next().await.unwrap(), Outcome::Drawn);
        client
            .batch_execute("UPDATE planet_images SET try_after = now() WHERE content IS NULL")
            .await
            .unwrap();
    }
    let status = status_router(worker);
    let metrics = fetch_text(&status, "/metrics").await;
    for line in [
        "universus_planet_images_failing 1",
        "universus_planet_images_waiting 1",
        "universus_planet_images_stored 3",
        "universus_planet_images_failed_total 3",
    ] {
        assert!(metrics.contains(line), "{line} in {metrics}");
    }
    fetch_text(&status, "/ready").await;
}

async fn fetch_text(app: &Router, uri: &str) -> String {
    let response = app
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK, "{uri}");
    let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn the_latest_look_goes_first_and_the_queue_has_an_end() {
    let db = TestDatabase::create().await;
    let (client, database) = (db.client().await, db.database());
    for seed in 1..=3 {
        database
            .order_planet_pictures(&[key(seed)], 1)
            .await
            .unwrap();
    }
    client
        .batch_execute(
            "UPDATE planet_images SET asked_at = now() - INTERVAL '1 minute' * (4 - seed)",
        )
        .await
        .unwrap();
    // Somebody looks at the oldest one again; an owner orders a fourth.
    database.order_planet_pictures(&[key(1)], 1).await.unwrap();
    database.order_planet_pictures(&[key(4)], 0).await.unwrap();
    let mut order = Vec::new();
    while let Some(picture) = database
        .claim_planet_picture(RENDERER_VERSION)
        .await
        .unwrap()
    {
        order.push(picture.key.seed);
    }
    assert_eq!(order, [4, 1, 3, 2]);

    client
        .batch_execute(
            "INSERT INTO planet_images (renderer_version, image, archetype, seed, phase,
                                        development, priority)
             SELECT 1, 'globe-128', 'ocean', number, 'day', 0, 1
             FROM generate_series(1, 5000) AS number",
        )
        .await
        .unwrap();
    assert_eq!(
        database.order_planet_pictures(&[key(9)], 0).await.unwrap(),
        0
    );
    assert_eq!(
        count(&client, "seed = 9 AND renderer_version <> 1").await,
        0
    );
}

/// Before version 36 the engine drew moons of its own beside a planet. Such a
/// picture must not stand in for the new one (IMG-018); a globe may.
#[tokio::test]
async fn a_wide_picture_with_invented_moons_never_stands_in() {
    let db = TestDatabase::create().await;
    let (client, database) = (db.client().await, db.database());
    for (image, shown) in [
        ("globe-128", true),
        ("orbit-1280", false),
        ("surface-1920", false),
    ] {
        client
            .execute(
                "INSERT INTO planet_images (renderer_version, image, archetype, seed, phase,
                     development, priority, content, drawn_at, used_at)
                 VALUES (35, $1, 'mercury-like', 1, 'day', 0, 0, '\\xab', now(), now())",
                &[&image],
            )
            .await
            .unwrap();
        let wanted = PictureKey {
            image: image.to_string(),
            ..key(1)
        };
        let found = database.planet_picture(&wanted).await.unwrap();
        assert_eq!(found.is_some(), shown, "{image}");
    }
}

#[tokio::test]
async fn old_pictures_go_when_newer_ones_are_there_or_space_runs_out() {
    let db = TestDatabase::create().await;
    let (client, database) = (db.client().await, db.database());
    let old = RENDERER_VERSION - 1;
    let store = |version: i32, seed: i64, development: i16, age: &'static str| {
        let client = &client;
        async move {
            client
                .execute(
                    &format!(
                        "INSERT INTO planet_images (renderer_version, image, archetype, seed, phase,
                             development, priority, content, drawn_at, used_at)
                         VALUES ($1, 'globe-128', 'mercury-like', $2, 'day', $3, 0,
                                 decode(repeat('ab', 1000), 'hex'), now() - INTERVAL '{age}',
                                 now() - INTERVAL '{age}')"
                    ),
                    &[&version, &seed, &development],
                )
                .await
                .unwrap();
        }
    };
    store(old, 1, 0, "2 days").await; // stands in, nothing newer
    store(old, 2, 0, "2 days").await; // replaced
    store(RENDERER_VERSION, 2, 0, "1 day").await;
    store(old, 3, 0, "40 days").await; // nobody looks
    store(RENDERER_VERSION, 4, 1, "8 days").await; // an earlier step
    store(RENDERER_VERSION, 4, 2, "1 hour").await;
    store(RENDERER_VERSION, 5, 1, "2 days").await; // an earlier step, still in use
    store(RENDERER_VERSION, 5, 2, "1 hour").await;
    database
        .order_planet_pictures(&[key(6), key(7)], 1)
        .await
        .unwrap();
    client
        .batch_execute(
            "UPDATE planet_images SET asked_at = now() - INTERVAL '2 hours' WHERE seed = 7",
        )
        .await
        .unwrap();
    assert!(
        !database
            .planet_picture(&key(1))
            .await
            .unwrap()
            .unwrap()
            .exact
    );
    let query = "SELECT seed, renderer_version, development FROM planet_images
                 ORDER BY seed, renderer_version, development";
    assert_eq!(
        database
            .clean_planet_pictures(RENDERER_VERSION, 1 << 30)
            .await
            .unwrap(),
        4
    );
    let rows = client.query(query, &[]).await.unwrap();
    let left = rows
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect::<Vec<(i64, i32, i16)>>();
    let now = RENDERER_VERSION;
    assert_eq!(
        left,
        [
            (1, old, 0),
            (2, now, 0),
            (4, now, 2),
            (5, now, 1),
            (5, now, 2),
            (6, now, 0)
        ]
    );
    // Room for two of them. The first was looked at above.
    assert_eq!(
        database
            .clean_planet_pictures(RENDERER_VERSION, 2_500)
            .await
            .unwrap(),
        3
    );
    assert_eq!(
        count(
            &client,
            "content IS NOT NULL AND (seed = 1 OR development = 2)"
        )
        .await,
        2
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_large_universe_orders_only_what_is_looked_at() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    sign_in(&db, "Bertil", "player").await;
    client
        .batch_execute(
            "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             SELECT (SELECT MAX(id) FROM users), 1, 'Old', 9, 1 + number / 15, 1 + number % 15
             FROM generate_series(0, 2999) AS number",
        )
        .await
        .unwrap();
    data(&app, "/api/planets", &ada).await;
    assert_eq!(
        count(&client, "TRUE").await,
        2,
        "icon and banner of the own planet"
    );
    let galaxy = data(&app, "/api/galaxy/9/1", &ada).await;
    assert_eq!(galaxy["slots"].as_array().unwrap().len(), 15);
    assert_eq!(
        count(&client, "TRUE").await,
        2,
        "a list alone orders nothing"
    );
    for slot in galaxy["slots"].as_array().unwrap() {
        fetch(&app, slot["iconUrl"].as_str().unwrap(), "*/*").await;
    }
    assert_eq!(count(&client, "TRUE").await, 17);
}

#[tokio::test]
async fn a_new_moon_at_the_same_place_looks_different() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let create = "INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields)
                  SELECT id, user_id, universe_id, 'Moon', 6000, 1 FROM planets";
    client.batch_execute(create).await.unwrap();
    // As if from before pictures: the same look as with the stored seed.
    let stored = data(&app, "/api/moons", &ada).await;
    client
        .batch_execute("UPDATE moons SET visual_seed = NULL")
        .await
        .unwrap();
    let first = data(&app, "/api/moons", &ada).await;
    client
        .batch_execute("UPDATE moons SET destroyed_at = now()")
        .await
        .unwrap();
    client.batch_execute(create).await.unwrap();
    let second = data(&app, "/api/moons", &ada).await;
    assert_eq!(second.as_array().unwrap().len(), 1);
    assert_eq!(stored[0]["iconUrl"], first[0]["iconUrl"]);
    assert_ne!(first[0]["iconUrl"], second[0]["iconUrl"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn gateways_share_the_pictures_of_all_shards() {
    let [first, second] = [
        TestDatabase::create().await,
        TestServer::start().await.create_database().await,
    ];
    let connection = |shard_id: &str, db: &TestDatabase| ShardConnection {
        shard_id: shard_id.to_string(),
        database_url: db.connection_url(),
    };
    let shards = ShardRouter::connect(
        Some(&first.connection_url()),
        &[
            connection("shard-1", &first),
            connection("shard-2", &second),
        ],
        b"a key for the addresses of accounts".to_vec(),
    )
    .unwrap();
    shards.start().await.unwrap();
    for shard in shards.shards() {
        shards.maintain_shard(shard).await.unwrap();
    }
    let gateway = || {
        build_router_with_dependencies(
            "gateway",
            Some(first.database()),
            AccountRepository::sharded(shards.clone()),
        )
    };
    let (one, other) = (gateway(), gateway());
    let clara = sign_in(&second, "Clara", "player").await;
    let planets = data(&one, "/api/planets", &clara).await;
    let icon = planets[0]["iconUrl"].as_str().unwrap();
    assert_eq!(
        icon,
        data(&other, "/api/planets", &clara).await[0]["iconUrl"]
    );
    assert_eq!(fetch(&one, icon, "*/*").await.source(), "base");
    let (here, there) = (first.client().await, second.client().await);
    assert_eq!(count(&here, "TRUE").await, 2);
    assert_eq!(count(&there, "TRUE").await, 0);
    draw_all(&worker(&first)).await;
    assert_eq!(fetch(&other, icon, "*/*").await.source(), "own");
}
