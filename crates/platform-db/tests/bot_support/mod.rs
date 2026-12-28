//! A universe with computer players, for tests here and in `app-bot-api`.
#![allow(dead_code)]

use std::sync::atomic::{AtomicU32, Ordering};

use platform_db::{
    AccountCreateInput, AuthSessionCreateInput, BotScope, Database, NewBots, StaffActor,
    StaffChange, StaffError, StaffRequest,
};
use platform_testkit::TestDatabase;
use serde_json::Value;
use tokio_postgres::Client;

pub struct Yard {
    pub db: TestDatabase,
    /// As the owner of the tables.
    pub client: Client,
    pub database: Database,
    pub staff: StaffActor,
    pub staff_id: i32,
    commands: AtomicU32,
}

pub struct Person {
    pub id: i32,
    pub planet_id: i32,
    pub place: (i32, i32, i32),
}

impl Yard {
    pub async fn create() -> Self {
        let db = TestDatabase::create().await;
        let client = db.client().await;
        let database = db.database();
        let keeper = register(&database, &client, "Keeper").await.id;
        db.grant_staff_role(keeper, "superadmin").await;
        let session = platform_auth::generate_secure_id();
        database
            .create_auth_session(AuthSessionCreateInput {
                account_id: keeper.to_string(),
                session_id: session.clone(),
                family_id: platform_auth::generate_secure_id(),
                refresh_token_digest: platform_auth::refresh_token_digest(&session).to_vec(),
                refresh_expiry_seconds: 86_400,
                max_active_sessions: 5,
                device_label: None,
                ip_digest: None,
                user_agent_digest: None,
                account_throttle_digest: vec![1; 32],
            })
            .await
            .unwrap();
        db.open_staff_session(&session).await;
        Self {
            staff: StaffActor::session(keeper, &session, None),
            staff_id: keeper,
            commands: AtomicU32::new(0),
            db,
            client,
            database,
        }
    }

    pub async fn change(&self, change: StaffChange) -> Result<Value, StaffError> {
        let number = self.commands.fetch_add(1, Ordering::Relaxed);
        self.database
            .staff_change(
                &self.staff,
                &StaffRequest {
                    command_id: format!("bot-test-{number}"),
                    reason: Some("A test".to_string()),
                    change,
                },
            )
            .await
    }

    /// Bots of universe 1 that are awake all day, with a turn due now.
    pub async fn bots(&self, count: i32, personality: Option<&str>, difficulty: i16) -> Vec<i32> {
        let made = self
            .change(StaffChange::CreateBots {
                universe_id: 1,
                count,
                settings: NewBots {
                    usernames: vec![],
                    exact_usernames: false,
                    planet_names: vec![],
                    stagger_hours: 0,
                    personality: personality.map(str::to_string),
                    difficulty,
                    active_from_hour: 0,
                    active_hours: 24,
                    capabilities: None,
                    actions_per_hour: 6,
                    show_badge: true,
                },
            })
            .await
            .expect("create bots");
        self.run("UPDATE bots SET seed = user_id, next_turn_at = now() - INTERVAL '1 second'")
            .await;
        made["bots"]
            .as_array()
            .unwrap()
            .iter()
            .map(|bot| bot["id"].as_i64().unwrap() as i32)
            .collect()
    }

    pub async fn pause(&self, scope: BotScope, paused: bool) {
        self.change(StaffChange::PauseBots { scope, paused })
            .await
            .expect("pause");
    }

    pub async fn person(&self, name: &str) -> Person {
        register(&self.database, &self.client, name).await
    }

    pub async fn home(&self, user_id: i32) -> Person {
        home(&self.client, user_id).await
    }

    pub async fn run(&self, sql: &str) {
        self.client
            .batch_execute(sql)
            .await
            .unwrap_or_else(|error| panic!("{sql}: {error:?}"));
    }

    pub async fn number(&self, sql: &str) -> i64 {
        self.client
            .query_one(sql, &[])
            .await
            .unwrap_or_else(|error| panic!("{sql}: {error:?}"))
            .get(0)
    }

    pub async fn number_of(&self, sql: String) -> i64 {
        self.number(&sql).await
    }

    pub async fn text(&self, sql: &str) -> String {
        self.client
            .query_one(sql, &[])
            .await
            .unwrap_or_else(|error| panic!("{sql}: {error:?}"))
            .get(0)
    }

    /// Moves everything back that the game times, as if `seconds` had passed.
    pub async fn pass(&self, seconds: i64) {
        // Launch facts cannot be changed, except without the triggers.
        let mut script = "BEGIN; SET LOCAL session_replication_role = replica;".to_string();
        for (table, columns, only) in [
            ("planets", "last_resource_update", "TRUE"),
            ("production_rate_changes", "changed_at", "TRUE"),
            (
                "construction_queue",
                "start_time end_time paused_at",
                "status IN ('queued', 'waiting')",
            ),
            (
                "research_queue",
                "start_time end_time paused_at",
                "status IN ('queued', 'waiting')",
            ),
            (
                "shipyard_queue",
                "start_time end_time paused_at next_unit_at",
                "status IN ('queued', 'waiting')",
            ),
            (
                "fleets",
                "departed_at recalled_at unadjusted_arrives_at arrives_at returns_at phase_due_at
                 departure_time arrival_time return_time",
                "TRUE",
            ),
            ("espionage_reports", "created_at", "TRUE"),
            ("combat_reports", "fought_at", "TRUE"),
            (
                "market_listings",
                "created_at expires_at accepted_at",
                "TRUE",
            ),
            ("bots", "next_turn_at last_turn_at", "TRUE"),
            ("bot_turns", "created_at finished_at", "TRUE"),
        ] {
            let columns = columns
                .split_whitespace()
                .map(|column| format!("{column} = {column} - INTERVAL '{seconds} seconds'"))
                .collect::<Vec<_>>()
                .join(", ");
            script.push_str(&format!("UPDATE {table} SET {columns} WHERE {only};"));
        }
        self.run(&format!("{script} COMMIT;")).await;
    }

    /// What the scheduler does.
    pub async fn tick(&self) {
        self.database
            .process_due_gameplay_queues(500)
            .await
            .unwrap();
        self.database
            .process_due_fleet_missions("test", 500, 30)
            .await
            .unwrap();
    }
}

async fn register(database: &Database, client: &Client, name: &str) -> Person {
    let account = database
        .register_account_in_universe(
            AccountCreateInput {
                username: name.to_string(),
                email: format!("{}@example.test", name.to_ascii_lowercase()),
                password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
            },
            Some(1),
        )
        .await
        .expect("register");
    let id = account.id.parse().unwrap();
    platform_testkit::verify_address(client, id).await;
    home(client, id).await
}

async fn home(client: &Client, user_id: i32) -> Person {
    let planet = client
        .query_one(
            "SELECT id, galaxy, system, position FROM planets
             WHERE user_id = $1 ORDER BY id LIMIT 1",
            &[&user_id],
        )
        .await
        .unwrap();
    Person {
        id: user_id,
        planet_id: planet.get(0),
        place: (planet.get(1), planet.get(2), planet.get(3)),
    }
}
