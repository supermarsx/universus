//! Sockets on the real database: what arrives, for whom, and when they close
//! (RTM-001 to RTM-010, CHT-004, CHT-006, CHT-009).

use std::time::{Duration, Instant};

use app_realtime_gateway::build_gateway;
use axum::http::StatusCode;
use futures_util::{SinkExt, StreamExt};
use hyper::body::to_bytes;
use platform_db::{
    delete_chat_line, AccountCreateInput, AuthSessionCreateInput, ChatChannelKind, Database,
    GameplayQueueInput,
};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tokio::time::timeout;
use tokio_postgres::Client;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Error, Message};

/// "Within a few seconds": the interval of the journal and some slack.
const SOON: Duration = Duration::from_secs(4);
const QUIET: Duration = Duration::from_millis(1_500);

struct Gateway {
    address: std::net::SocketAddr,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Gateway {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Gateway {
    async fn start(database: Database, redis_url: Option<&str>) -> Self {
        let app = build_gateway(database, redis_url).await.unwrap();
        let server = axum::Server::bind(&([127, 0, 0, 1], 0).into()).serve(app.into_make_service());
        let address = server.local_addr();
        let task = tokio::spawn(async move {
            let _ = server.await;
        });
        let gateway = Self { address, task };
        for _ in 0..50 {
            if gateway.get("/ready").await.0 == StatusCode::OK {
                return gateway;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the gateway does not get ready");
    }

    async fn get(&self, path: &str) -> (StatusCode, Value) {
        let uri = format!("http://{}{path}", self.address).parse().unwrap();
        let response = hyper::Client::new().get(uri).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body()).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    async fn try_open(&self, player: &Player) -> Result<Socket, Error> {
        let mut request = format!("ws://{}/ws", self.address)
            .into_client_request()
            .unwrap();
        request.headers_mut().insert(
            "authorization",
            format!("Bearer {}", player.token).parse().unwrap(),
        );
        let (stream, _) = tokio_tungstenite::connect_async(request).await?;
        Ok(Socket(stream))
    }

    async fn open(&self, player: &Player) -> Socket {
        let mut socket = self.try_open(player).await.unwrap();
        let ready = socket.frame(SOON).await.unwrap();
        assert_eq!(ready["type"], "ready");
        assert_eq!(ready["user_id"], player.id.to_string());
        assert_eq!(
            ready["subscriptions"],
            json!([
                "global",
                "u:1",
                format!("u:1:notifications:{}", player.id),
                format!("u:1:player:{}", player.id)
            ])
        );
        socket
    }
}

struct Socket(
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
);

impl Socket {
    /// The next text frame, or the close code.
    async fn next(&mut self, limit: Duration) -> Option<Result<Value, u16>> {
        timeout(limit, async {
            loop {
                match self.0.next().await {
                    Some(Ok(Message::Text(text))) => {
                        return Ok(serde_json::from_str(&text).unwrap());
                    }
                    Some(Ok(Message::Close(frame))) => {
                        return Err(frame.map_or(0, |frame| u16::from(frame.code)));
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) | None => return Err(0),
                }
            }
        })
        .await
        .ok()
    }

    async fn frame(&mut self, limit: Duration) -> Option<Value> {
        self.next(limit).await.map(|next| next.expect("closed"))
    }

    /// Waits for an event of this type and returns its channel and payload.
    async fn event(&mut self, wanted: &str) -> (String, Value) {
        let until = Instant::now() + SOON;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let frame = self
                .frame(left)
                .await
                .unwrap_or_else(|| panic!("no {wanted} arrived"));
            if frame["type"] != "event" {
                continue;
            }
            let event = serde_json::from_str::<Value>(frame["event"].as_str().unwrap()).unwrap();
            if event["eventType"] == wanted {
                return (
                    frame["channel"].as_str().unwrap().to_string(),
                    event["payload"].clone(),
                );
            }
        }
    }

    /// Everything that arrives within [`QUIET`].
    async fn rest(&mut self) -> Vec<String> {
        let mut events = Vec::new();
        while let Some(frame) = self.frame(QUIET).await {
            events.push(frame["event"].as_str().unwrap_or_default().to_string());
        }
        events
    }

    async fn close_code(&mut self, limit: Duration) -> Option<u16> {
        let until = Instant::now() + limit;
        while let Some(next) = self
            .next(until.saturating_duration_since(Instant::now()))
            .await
        {
            if let Err(code) = next {
                return Some(code);
            }
        }
        None
    }

    async fn ask(&mut self, frame: Value) -> Value {
        self.0.send(Message::Text(frame.to_string())).await.unwrap();
        self.frame(SOON).await.unwrap()
    }
}

struct Player {
    id: i32,
    token: String,
    session_id: String,
    planet_id: i32,
}

struct World {
    db: TestDatabase,
    database: Database,
    client: Client,
}

impl World {
    async fn new() -> Self {
        let db = TestDatabase::create().await;
        Self {
            database: db.database(),
            client: db.client().await,
            db,
        }
    }

    async fn player(&self, name: &str) -> Player {
        let account = self
            .database
            .register_account_with_starting_state(AccountCreateInput {
                username: name.to_string(),
                email: format!("{name}@example.test"),
                password_hash: "!test!".to_string(),
            })
            .await
            .unwrap();
        let id = account.id.parse::<i32>().unwrap();
        self.run(&format!(
            "UPDATE users SET email_verified = TRUE WHERE id = {id}"
        ))
        .await;
        self.sign_in(id, name).await
    }

    async fn sign_in(&self, id: i32, name: &str) -> Player {
        let sessions = self
            .client
            .query_one("SELECT COUNT(*) FROM auth_sessions", &[])
            .await
            .unwrap()
            .get::<_, i64>(0);
        let issue = self
            .database
            .create_auth_session(AuthSessionCreateInput {
                account_id: id.to_string(),
                session_id: format!("{sessions:s>43}"),
                family_id: format!("{sessions:f>43}"),
                refresh_token_digest: vec![u8::try_from(sessions).unwrap(); 32],
                refresh_expiry_seconds: 86_400,
                max_active_sessions: 50,
                device_label: None,
                ip_digest: None,
                user_agent_digest: None,
                account_throttle_digest: vec![2; 32],
            })
            .await
            .unwrap();
        let token = platform_auth::generate_session_token_with_email(
            &platform_auth::AuthConfig::from_env(),
            &issue.principal.user_id,
            name,
            None,
            "player",
            Some(issue.principal.universe_id),
            &issue.session_id,
            issue.principal.auth_epoch,
        )
        .unwrap();
        let planet_id = self
            .client
            .query_one("SELECT MIN(id) FROM planets WHERE user_id = $1", &[&id])
            .await
            .unwrap()
            .get(0);
        Player {
            id,
            token,
            session_id: issue.session_id,
            planet_id,
        }
    }

    async fn run(&self, sql: &str) {
        self.client.batch_execute(sql).await.unwrap();
    }

    async fn alliance(&self, members: &[&Player]) -> i32 {
        self.run(&format!(
            "INSERT INTO alliances (id, name, tag, founder_id) VALUES (7, 'Test', 'TST', {})",
            members[0].id
        ))
        .await;
        for member in members {
            self.run(&format!(
                "INSERT INTO alliance_members (alliance_id, user_id) VALUES (7, {})
                 ON CONFLICT DO NOTHING",
                member.id
            ))
            .await;
        }
        self.channel(members[0], ChatChannelKind::Alliance).await
    }

    async fn channel(&self, player: &Player, kind: ChatChannelKind) -> i32 {
        self.database
            .chat_channels(player.id)
            .await
            .unwrap()
            .into_iter()
            .find(|channel| channel.kind == kind)
            .unwrap()
            .id
    }

    async fn say(&self, player: &Player, channel: i32, text: &str) -> i64 {
        self.run("UPDATE chat_channels SET rate_limit_seconds = 0")
            .await;
        self.database
            .send_chat_line(player.id, channel, &text.replace(' ', "_"), text)
            .await
            .unwrap()
            .line
            .id
    }

    async fn notice(&self, player: &Player) {
        self.run(&format!(
            "INSERT INTO notifications (user_id, notification_type_id, title, message)
             SELECT {}, MIN(id), 'Secret title', 'Secret text' FROM notification_types",
            player.id
        ))
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_completed_build_reaches_the_open_socket_of_its_owner() {
    let world = World::new().await;
    let (anna, ben) = (world.player("Anna").await, world.player("Ben").await);
    // Two instances without a broker.
    let first = Gateway::start(world.database.clone(), None).await;
    let second = Gateway::start(world.db.database(), None).await;
    let mut sockets = [first.open(&anna).await, second.open(&anna).await];
    let mut other = first.open(&ben).await;

    world
        .database
        .gameplay_enqueue_building(&GameplayQueueInput {
            user_id: anna.id.to_string(),
            planet_id: anna.planet_id.to_string(),
            item_type: "metal_mine".to_string(),
            target_level: Some(1),
            quantity: None,
            metal_cost: 0,
            crystal_cost: 0,
            deuterium_cost: 0,
            energy_required: 0,
            duration_seconds: 0,
        })
        .await
        .unwrap();
    for socket in &mut sockets {
        assert_eq!(socket.event("building.changed").await.1["status"], "queued");
    }
    let done = world
        .database
        .process_due_gameplay_queues(10)
        .await
        .unwrap();
    assert_eq!(done.buildings, 1);
    for socket in &mut sockets {
        let (channel, payload) = socket.event("building.changed").await;
        assert_eq!(channel, format!("u:1:player:{}", anna.id));
        assert_eq!(payload["status"], "completed");
        assert_eq!(payload["planetId"], anna.planet_id);
    }
    assert!(other.rest().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn alliance_chat_reaches_members_and_stops_when_they_leave() {
    let world = World::new().await;
    let (anna, ben, eve) = (
        world.player("Anna").await,
        world.player("Ben").await,
        world.player("Eve").await,
    );
    let channel = world.alliance(&[&anna, &ben]).await;
    let gateway = Gateway::start(world.database.clone(), None).await;
    let (mut member, mut outsider) = (gateway.open(&ben).await, gateway.open(&eve).await);
    let name = format!("u:1:chat:{channel}");

    let refused = outsider
        .ask(json!({ "type": "subscribe", "channel": name }))
        .await;
    assert_eq!(refused["code"], "forbidden_channel");
    let accepted = member
        .ask(json!({ "type": "subscribe", "channel": name }))
        .await;
    assert_eq!(accepted["type"], "subscribed");

    world
        .run(&format!(
            "INSERT INTO player_cosmetics(user_id,cosmetic_code,kind,source,worn)
            VALUES ({},'catpilot-avatar','avatar','matrix',TRUE)",
            anna.id
        ))
        .await;
    let line = world.say(&anna, channel, "secret plan").await;
    let (heard_on, payload) = member.event("chat.line").await;
    assert_eq!(heard_on, name);
    assert_eq!(payload["id"], line);
    assert_eq!(payload["author"], "Anna");
    assert_eq!(payload["text"], "secret plan");
    assert_eq!(payload["avatar"], "catpilot-avatar");
    let update = world
        .database
        .change_own_chat_line(anna.id, line, Some("new plan"))
        .await
        .unwrap();
    assert_eq!(member.event("chat.edited").await.1, update);

    let mut staff = world.db.client().await;
    let transaction = staff.transaction().await.unwrap();
    delete_chat_line(&transaction, line).await.unwrap().unwrap();
    transaction.commit().await.unwrap();
    assert_eq!(member.event("chat.deleted").await.1["lineId"], line);

    // Thrown out: the next line, sent at once, does not arrive any more, although
    // the socket is still open and once subscribed.
    world
        .run(&format!(
            "DELETE FROM alliance_members WHERE user_id = {}",
            ben.id
        ))
        .await;
    world.say(&anna, channel, "without ben").await;
    member.event("alliance.membership_changed").await;
    let heard = member.rest().await;
    assert!(heard.is_empty(), "{heard:?}");
    let refused = member
        .ask(json!({ "type": "subscribe", "channel": name }))
        .await;
    assert_eq!(refused["code"], "forbidden_channel");
    assert!(outsider.rest().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn global_chat_passes_over_those_who_blocked_the_author() {
    let world = World::new().await;
    let (anna, ben, eve) = (
        world.player("Anna").await,
        world.player("Ben").await,
        world.player("Eve").await,
    );
    let channel = world.channel(&anna, ChatChannelKind::Global).await;
    world
        .database
        .block_player(
            ben.id,
            platform_db::BlockTarget::Id(anna.id),
            platform_db::BlockScope::Chat,
            None,
        )
        .await
        .unwrap();
    let gateway = Gateway::start(world.database.clone(), None).await;
    let (mut blocker, mut reader) = (gateway.open(&ben).await, gateway.open(&eve).await);
    let id = world.say(&anna, channel, "hello").await;
    assert_eq!(reader.event("chat.line").await.1["text"], "hello");
    let update = world
        .database
        .change_own_chat_line(anna.id, id, Some("corrected"))
        .await
        .unwrap();
    assert_eq!(reader.event("chat.edited").await.1, update);
    assert!(blocker.rest().await.is_empty());
}

/// SEC-4: each cause closes the socket within seconds, with the code that makes
/// the window look at its session, and leaves the others open.
#[tokio::test(flavor = "multi_thread")]
async fn sockets_close_soon_after_the_session_ends() {
    let world = World::new().await;
    let bystander = world.player("Bystander").await;
    let gateway = Gateway::start(world.database.clone(), None).await;
    let mut open = gateway.open(&bystander).await;
    let causes = [
        (
            "logout",
            "UPDATE auth_sessions SET revoked_at = now(), revoke_reason = 'logout'
             WHERE session_id = '{session}'",
        ),
        ("ban", "UPDATE users SET is_banned = TRUE WHERE id = {user}"),
        (
            "password",
            "UPDATE users SET auth_epoch = auth_epoch + 1 WHERE id = {user}",
        ),
        (
            "erasure",
            "UPDATE users SET privacy_restriction_active = TRUE WHERE id = {user}",
        ),
        // Nobody writes anything when this happens.
        (
            "expiry",
            "ALTER TABLE auth_sessions DISABLE TRIGGER live_session_ended;
             UPDATE auth_sessions SET expires_at = now() + interval '2 seconds'
             WHERE session_id = '{session}';
             ALTER TABLE auth_sessions ENABLE TRIGGER live_session_ended",
        ),
    ];
    for (cause, change) in causes {
        let player = world.player(cause).await;
        let change = change
            .replace("{session}", &player.session_id)
            .replace("{user}", &player.id.to_string());
        let mut socket = if cause == "expiry" {
            // Known to the socket when it opens.
            world.run(&change).await;
            gateway.open(&player).await
        } else {
            let socket = gateway.open(&player).await;
            world.run(&change).await;
            socket
        };
        assert_eq!(
            socket.close_code(Duration::from_secs(5)).await,
            Some(1008),
            "{cause}"
        );
        assert!(gateway.try_open(&player).await.is_err(), "{cause}");
    }
    assert!(open.close_code(QUIET).await.is_none());
}

/// What a merge does to the sessions of its source, without an event for each.
/// IDN-005: seven days without a verified address, then nothing until it is.
#[tokio::test(flavor = "multi_thread")]
async fn an_account_past_the_verification_limit_loses_its_socket() {
    let world = World::new().await;
    let gateway = Gateway::start(world.database.clone(), None).await;
    let http = |player: &Player| {
        hyper::Request::get(format!("http://{}/api/realtime/channels", gateway.address))
            .header("authorization", format!("Bearer {}", player.token))
            .body(hyper::Body::empty())
            .unwrap()
    };
    let ask = |request| async move {
        hyper::Client::new()
            .request(request)
            .await
            .unwrap()
            .status()
    };
    // The time runs out by itself, which nobody writes down; and staff or a
    // changed setting move it.
    for (name, sooner) in [("Clock", "2 seconds"), ("Moved", "-1 seconds")] {
        let player = world.player(name).await;
        world
            .run(&format!(
                "UPDATE users SET email_verified = FALSE WHERE id = {}",
                player.id
            ))
            .await;
        let mut socket = gateway.open(&player).await;
        // Until then everything arrives, also what it is told about the limit.
        world.notice(&player).await;
        socket.event("notification.created").await;
        let limit = format!(
            "UPDATE users SET verification_due_at = now() + interval '{sooner}' WHERE id = {}",
            player.id
        );
        world.run(&limit).await;
        assert_eq!(
            socket.close_code(Duration::from_secs(5)).await,
            Some(1008),
            "{name}"
        );
        match gateway.try_open(&player).await {
            Err(Error::Http(answer)) => assert_eq!(answer.status(), 403, "{name}"),
            Err(error) => panic!("{name}: {error}"),
            Ok(_) => panic!("{name}: subscribed again"),
        }
        assert_eq!(ask(http(&player)).await, StatusCode::FORBIDDEN);

        world
            .run(&format!(
                "UPDATE users SET email_verified = TRUE WHERE id = {}",
                player.id
            ))
            .await;
        let mut socket = gateway.open(&player).await;
        world.notice(&player).await;
        socket.event("notification.created").await;
        assert_eq!(ask(http(&player)).await, StatusCode::OK);
    }
}

/// IDN-003: new terms end the game until they are accepted, here as at the API
/// gateway. The terms are a setting of the process, so this test runs itself
/// again in a process of its own.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_arrives_before_the_current_terms_are_accepted() {
    if std::env::var("TERMS_VERSION").as_deref() != Ok("2") {
        let own = tokio::task::spawn_blocking(|| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "nothing_arrives_before_the_current_terms_are_accepted",
                    "--nocapture",
                ])
                .env("TERMS_VERSION", "2")
                .env("MINIMUM_AGE", "16")
                .output()
                .unwrap()
        })
        .await
        .unwrap();
        let said = String::from_utf8_lossy(&own.stdout) + String::from_utf8_lossy(&own.stderr);
        assert!(own.status.success() && said.contains("1 passed"), "{said}");
        return;
    }
    let world = World::new().await;
    let gateway = Gateway::start(world.database.clone(), None).await;
    let player = world.player("Anna").await;
    let accept = |version: &str, minimum_age: i32| {
        let terms = platform_auth::AcceptedTerms {
            version: version.to_string(),
            minimum_age,
        };
        let (database, id) = (world.database.clone(), player.id);
        async move { database.accept_terms(id, &terms).await.unwrap() }
    };
    let list = || async {
        let request =
            hyper::Request::get(format!("http://{}/api/realtime/channels", gateway.address))
                .header("authorization", format!("Bearer {}", player.token))
                .body(hyper::Body::empty())
                .unwrap();
        let answer = hyper::Client::new().request(request).await.unwrap();
        let status = answer.status();
        let body = to_bytes(answer.into_body()).await.unwrap();
        let body = serde_json::from_slice::<Value>(&body).unwrap();
        (status, body["code"].as_str().map(str::to_string))
    };
    let refused = (
        StatusCode::FORBIDDEN,
        Some("terms_acceptance_required".to_string()),
    );
    // Never asked, an older version, and a lower age than is asked for now.
    for (version, minimum_age) in [(None, 0), (Some("1"), 16), (Some("2"), 13)] {
        if let Some(version) = version {
            accept(version, minimum_age).await;
        }
        assert_eq!(list().await, refused, "{version:?}");
        match gateway.try_open(&player).await {
            Err(Error::Http(answer)) => assert_eq!(answer.status(), 403, "{version:?}"),
            Err(error) => panic!("{version:?}: {error}"),
            Ok(_) => panic!("{version:?}: connected"),
        }
    }
    accept("2", 16).await;
    assert_eq!(list().await, (StatusCode::OK, None));
    let mut socket = gateway.open(&player).await;
    world.notice(&player).await;
    socket.event("notification.created").await;

    // An open connection asks the same question whenever it looks again.
    world
        .run("DELETE FROM account_terms_acceptances WHERE terms_version = '2'")
        .await;
    world
        .run(&format!(
            "UPDATE users SET email_verified = FALSE WHERE id = {}",
            player.id
        ))
        .await;
    assert_eq!(socket.close_code(Duration::from_secs(5)).await, Some(1008));
}

#[tokio::test(flavor = "multi_thread")]
async fn play_hours_close_sockets_without_revoking_the_session() {
    let world = World::new().await;
    let player = world.player("Nova").await;
    let gateway = Gateway::start(world.database.clone(), None).await;
    let mut socket = gateway.open(&player).await;
    world
        .run(
            "UPDATE universes SET play_hours=jsonb_build_object('timeZone','UTC','windows',
              jsonb_build_array(jsonb_build_object('days',jsonb_build_array(
                 extract(isodow FROM (now() AT TIME ZONE 'UTC')::date + 3)::integer),
                 'start','00:00','end','24:00'))) WHERE id=1;
              SELECT live_universe_changed(1)",
        )
        .await;
    assert_eq!(socket.next(SOON).await, Some(Err(1013)));
    assert!(
        matches!(gateway.try_open(&player).await,Err(Error::Http(reply)) if reply.status().as_u16()==403)
    );
    world
        .run("UPDATE universes SET play_hours=NULL WHERE id=1; SELECT live_universe_changed(1)")
        .await;
    timeout(SOON, async {
        while gateway.try_open(&player).await.is_err() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    gateway.open(&player).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_event_checks_every_session_of_a_universe() {
    let world = World::new().await;
    let (anna, ben) = (world.player("Anna").await, world.player("Ben").await);
    let gateway = Gateway::start(world.database.clone(), None).await;
    let (mut moved, mut stays) = (gateway.open(&anna).await, gateway.open(&ben).await);
    world
        .run(&format!(
            "BEGIN;
             SET LOCAL universus.live_events = 'off';
             UPDATE users SET auth_epoch = auth_epoch + 1 WHERE id = {};
             SELECT live_universe_changed(1);
             COMMIT;",
            anna.id
        ))
        .await;
    assert_eq!(stays.event("universe.changed").await.0, "u:1");
    assert_eq!(moved.close_code(Duration::from_secs(8)).await, Some(1008));
    assert!(stays.close_code(Duration::from_secs(5)).await.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_staff_role_closes_the_socket_and_staff_channels() {
    let world = World::new().await;
    // The last superadmin could not be removed.
    let other = world.player("Other").await;
    world.db.grant_staff_role(other.id, "superadmin").await;
    let staff = world.player("Staff").await;
    world.db.grant_staff_role(staff.id, "superadmin").await;
    // A change of the role ends the sessions before it.
    let staff = world.sign_in(staff.id, "Staff").await;
    world.db.open_staff_session(&staff.session_id).await;
    let gateway = Gateway::start(world.database.clone(), None).await;
    let mut socket = gateway.open(&staff).await;
    let answer = socket
        .ask(json!({ "type": "subscribe", "channel": "ops.scheduler" }))
        .await;
    assert_eq!(answer["type"], "subscribed");
    world
        .run(&format!(
            "DELETE FROM staff_role_grants WHERE user_id = {}",
            staff.id
        ))
        .await;
    assert_eq!(socket.close_code(SOON).await, Some(1008));
    // The account itself is fine; it comes back as a player.
    let staff = world.sign_in(staff.id, "Staff").await;
    let mut socket = gateway.open(&staff).await;
    let answer = socket
        .ask(json!({ "type": "subscribe", "channel": "ops.scheduler" }))
        .await;
    assert_eq!(answer["code"], "forbidden_channel");
}

/// RTM-006, RTM-010: nothing that is stored depends on the broker, and it is used
/// again without a restart.
#[tokio::test(flavor = "multi_thread")]
async fn a_broker_outage_does_not_stop_live_updates() {
    let world = World::new().await;
    let anna = world.player("Anna").await;
    // Nothing listens there.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let url = format!("redis://127.0.0.1:{port}");
    let gateway = Gateway::start(world.database.clone(), Some(&url)).await;
    let (_, ready) = gateway.get("/ready").await;
    assert_eq!(ready["status"], "degraded");
    assert_eq!(ready["cache_connected"], false);
    let mut socket = gateway.open(&anna).await;
    world.notice(&anna).await;
    let (channel, payload) = socket.event("notification.created").await;
    assert_eq!(channel, format!("u:1:notifications:{}", anna.id));
    assert!(payload["notificationId"].is_number());
    assert!(!payload.to_string().contains("Secret"));
}

/// The database goes away and comes back: sockets end, and new ones work
/// without a restart of the gateway.
#[tokio::test(flavor = "multi_thread")]
async fn a_database_outage_closes_sockets_and_heals() {
    let world = World::new().await;
    let anna = world.player("Anna").await;
    let gateway = Gateway::start(world.database.clone(), None).await;
    let mut socket = gateway.open(&anna).await;
    world.run("ALTER TABLE live_events RENAME TO hidden").await;
    assert_eq!(socket.close_code(Duration::from_secs(20)).await, Some(1013));
    assert_eq!(
        gateway.get("/ready").await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    match gateway.try_open(&anna).await {
        Err(Error::Http(response)) => {
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        }
        _ => panic!("a socket without events was opened"),
    }
    world.run("ALTER TABLE hidden RENAME TO live_events").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let mut socket = gateway.open(&anna).await;
    world.notice(&anna).await;
    socket.event("notification.created").await;
}

/// RTM-008: a window that reads nothing is cut off, and the others are served.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_client_delays_nobody() {
    let world = World::new().await;
    let (slow, quick) = (world.player("Slow").await, world.player("Quick").await);
    let channel = world.channel(&quick, ChatChannelKind::Global).await;
    let gateway = Gateway::start(world.database.clone(), None).await;
    let stuck = gateway.open(&slow).await;
    let mut healthy = gateway.open(&quick).await;
    let text = "\u{1F680}".repeat(500);
    let mut heard = 0;
    let mut longest = Duration::ZERO;
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        world
            .run(&format!(
                "INSERT INTO chat_messages (channel_id, user_id, message)
                 SELECT {channel}, {}, '{text}' FROM generate_series(1, 25)",
                quick.id
            ))
            .await;
        let start = Instant::now();
        for _ in 0..25 {
            healthy.event("chat.line").await;
            heard += 1;
        }
        longest = longest.max(start.elapsed());
        let (_, state) = gateway.get("/ready").await;
        if state["active_connections"] == 1 {
            break;
        }
        assert!(Instant::now() < until, "the stuck socket is still open");
    }
    println!("cut off after {heard} lines; the longest wait of the other was {longest:?}");
    assert!(longest < Duration::from_secs(3), "{longest:?}");
    drop(stuck);
}

/// RTM-009: a client that floods the gateway is cut off.
#[tokio::test(flavor = "multi_thread")]
async fn a_flooding_client_is_cut_off() {
    let world = World::new().await;
    let anna = world.player("Anna").await;
    let gateway = Gateway::start(world.database.clone(), None).await;
    let mut socket = gateway.open(&anna).await;
    for _ in 0..100 {
        let ping = Message::Text(json!({ "type": "ping", "nonce": null }).to_string());
        if socket.0.send(ping).await.is_err() {
            break;
        }
    }
    let code = socket.close_code(SOON).await;
    assert!(matches!(code, Some(1008 | 0)), "{code:?}");
}
