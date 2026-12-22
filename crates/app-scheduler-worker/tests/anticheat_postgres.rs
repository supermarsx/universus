//! Anti-cheat from the first gift to the lifted ban: fleets and appeals over
//! HTTP, rules by the real scheduler program, PostgreSQL. Rows are written
//! directly only to stock planets and to move clocks.

mod support;

use platform_db::{StaffActor, StaffChange, StaffRequest};
use platform_testkit::TestDatabase;
use reqwest::StatusCode;
use serde_json::{json, Value};
use support::{finish_phase, serve_gateway, Player};
use tokio_postgres::Client;

async fn text(client: &Client, sql: &str) -> String {
    client
        .query_one(&format!("SELECT ({sql})::TEXT"), &[])
        .await
        .unwrap()
        .get::<_, Option<String>>(0)
        .unwrap_or_default()
}

/// The programs of two workers, started together.
async fn two_workers(db: &TestDatabase) {
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
    let url = db.connection_url();
    let outputs = tokio::task::spawn_blocking(move || {
        [1, 2]
            .map(|_| {
                std::process::Command::new(env!("CARGO_BIN_EXE_app-scheduler-worker"))
                    .env("DATABASE_URL", &url)
                    .env("SCHEDULER_RUN_ONCE", "true")
                    .env("ANTICHEAT_INTERVAL_SECS", "1")
                    .env_remove("REALTIME_GATEWAY_URL")
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn()
                    .unwrap()
            })
            .map(|worker| worker.wait_with_output().unwrap())
    })
    .await
    .unwrap();
    for output in outputs {
        assert!(
            output.status.success(),
            "scheduler: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

async fn log_in(player: &Player) -> (StatusCode, Value) {
    let response = player
        .http
        .post(format!("{}/api/auth/login", player.base))
        .json(&json!({"email": "smurf@example.test", "password": "Str0ng-Commander-Password"}))
        .send()
        .await
        .unwrap();
    (response.status(), response.json().await.unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn gifts_day_after_day_end_in_one_ban_and_an_appeal_ends_that() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let base = serve_gateway(&db).await;
    let smurf = Player::register(&base, &client, "Smurf").await;
    let main = Player::register(&base, &client, "Mainlord").await;
    client
        .batch_execute(&format!(
            "UPDATE planets SET metal = 900000, crystal = 900000, deuterium = 9000000,
                    last_resource_update = clock_timestamp();
             UPDATE planets SET battleship = 50 WHERE id = {};
             UPDATE planets SET battleship = 400 WHERE id = {};
             INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE research SET computer_technology = 5;
             UPDATE player_scores SET total_score = 2000 WHERE user_id = {};
             UPDATE player_scores SET total_score = 9000 WHERE user_id = {};",
            smurf.planet_id, main.planet_id, smurf.id, main.id
        ))
        .await
        .unwrap();
    let database = db.database();
    let boss = Player::register(&base, &client, "Warden").await;
    db.grant_staff_role(boss.id, "superadmin").await;
    let session = text(
        &client,
        &format!(
            "SELECT session_id FROM auth_sessions WHERE user_id = {}",
            boss.id
        ),
    )
    .await;
    db.open_staff_session(&session).await;
    let boss = StaffActor::session(boss.id, &session, None);
    let decide = |command: String, change: StaffChange| {
        let (database, boss) = (&database, &boss);
        async move {
            let request = StaffRequest {
                command_id: command,
                reason: Some("We looked at it".to_string()),
                change,
            };
            database.staff_change(boss, &request).await.unwrap()
        }
    };
    for day in 1..=3 {
        let mut order = smurf.flight(
            &format!("gift-{day}"),
            "transport",
            main.coordinates,
            "battleship",
            40,
        );
        order["cargo"] = json!({"metal": 10_000, "crystal": 0, "deuterium": 0});
        smurf.order("/api/fleet/send", &order).await;
        finish_phase(&db, &client).await;
        two_workers(&db).await;
        assert_eq!(
            text(
                &client,
                "SELECT string_agg(rule_key || ' ' || severity, ',') FROM antiabuse_findings"
            )
            .await,
            vec!["pushing 3"; day].join(","),
            "day {day}"
        );
        // Gifts ban nobody until a person has confirmed them (ANT-005).
        assert_eq!(
            text(&client, "SELECT COUNT(*) FROM account_suspensions").await,
            "0"
        );
        let finding = text(&client, "SELECT MAX(id) FROM antiabuse_findings").await;
        let judgement = StaffChange::JudgeFinding {
            finding_id: finding.parse().unwrap(),
            confirmed: true,
        };
        decide(format!("judge-finding-{day}"), judgement).await;
        two_workers(&db).await;
        assert_eq!(
            text(&client, "SELECT COUNT(*) FROM account_suspensions").await,
            if day == 3 { "1" } else { "0" }
        );
        if day < 3 {
            finish_phase(&db, &client).await;
            client
                .batch_execute(
                    "UPDATE antiabuse_findings SET found_at = found_at - INTERVAL '25 hours',
                            covers_until = covers_until - INTERVAL '25 hours';",
                )
                .await
                .unwrap();
        }
    }
    two_workers(&db).await;
    let notices = format!(
        "SELECT COUNT(*) FROM notifications AS notice WHERE user_id = {}
           AND to_jsonb(notice)::TEXT LIKE '%account_banned%'",
        smurf.id
    );
    assert_eq!(
        text(&client, "SELECT COUNT(*) FROM account_suspensions").await,
        "1"
    );
    assert_eq!(text(&client, &notices).await, "1", "told once");
    // What it took stands next to the ban.
    assert_eq!(
        text(
            &client,
            "SELECT rule_key || ' ' || jsonb_array_length(evidence->'findings')
             FROM account_suspensions"
        )
        .await,
        "repeated_violations 3"
    );

    // Out of the game, with a way to answer.
    assert_eq!(smurf.get("/api/planets").await.0, StatusCode::UNAUTHORIZED);
    let (status, refused) = log_in(&smurf).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert!(refused["endsAtUnix"].is_i64());
    let appeal = json!({"token": refused["appealToken"], "text": "He is my brother"});
    let response = smurf
        .http
        .post(format!("{base}/api/appeals"))
        .json(&appeal)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);

    let appeal_id = text(&client, "SELECT id FROM ban_appeals").await;
    let accept = StaffChange::DecideAppeal {
        appeal_id: appeal_id.parse().unwrap(),
        accept: true,
    };
    decide("accept-appeal-1".to_string(), accept).await;
    let (status, answer) = log_in(&smurf).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    two_workers(&db).await;
    assert_eq!(
        text(&client, "SELECT COUNT(*) FROM account_suspensions").await,
        "1"
    );
}
