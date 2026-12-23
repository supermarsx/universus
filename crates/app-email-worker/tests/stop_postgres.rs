//! The service is told to stop while the mail server has a message (WRK-005).
#![cfg(unix)] // the signal exists nowhere else

mod support;

use std::time::Duration;

use platform_auth::AuthConfig;
use platform_db::{COMMUNICATION_SCOPE_DISPATCH, COMMUNICATION_SCOPE_GLOBAL};
use platform_testkit::{free_port, Program};
use support::{turn, Behaviour, MailServer, Site};
use tokio::time::{sleep, Instant};

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_a_message_under_way_is_recorded_and_not_sent_again() {
    let _turn = turn().await;
    let site = Site::open().await;
    let mail = MailServer::start().await;
    // Longer than other services may take to stop.
    mail.set(
        "alice@example.test",
        Some(Behaviour::Slow(Duration::from_secs(12))),
    );
    let token = platform_auth::generate_service_token(
        &AuthConfig::from_env(),
        "email-worker",
        "universus",
        &[COMMUNICATION_SCOPE_DISPATCH, COMMUNICATION_SCOPE_GLOBAL],
        600,
    )
    .unwrap();
    let token_file = std::env::temp_dir().join(format!("{}.jwt", site.db.name()));
    std::fs::write(&token_file, token).unwrap();
    let (url, mail_url, port) = (site.db.connection_url(), mail.url(), free_port());
    let mut program = Program::start(
        env!("CARGO_BIN_EXE_app-email-worker"),
        &[
            ("DATABASE_URL", &url),
            (
                "COMMUNICATION_SERVICE_TOKEN_FILE",
                token_file.to_str().unwrap(),
            ),
            (
                "COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64",
                "dW5pdmVyc3VzLWxvY2FsLWV2aWRlbmNlLWtleS12MDE=",
            ),
            ("EMAIL_PROVIDER_URL", &mail_url),
            ("EMAIL_FROM", "Universus <no-reply@universus.test>"),
            ("EMAIL_WORKER_POLL_MILLIS", "100"),
            ("EMAIL_WORKER_HEALTH_PORT", &port.to_string()),
        ],
    );
    program.listens(port).await;
    // Asks nothing, and must not hold it up.
    let _idle = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let user_id = site.register("Alice").await;
    let count = |what: &'static str| {
        let sql = &site.sql;
        async move {
            let query = format!("SELECT COUNT(*) FROM communication_outbox WHERE {what}");
            sql.query_one(&query, &[&user_id])
                .await
                .unwrap()
                .get::<_, i64>(0)
        }
    };
    let begun = Instant::now();
    while count("user_id = $1 AND send_started_at IS NOT NULL").await == 0 {
        assert!(begun.elapsed() < Duration::from_secs(30), "nothing is sent");
        sleep(Duration::from_millis(50)).await;
    }
    program.tell_to_stop();
    sleep(Duration::from_secs(2)).await;
    assert!(program.runs(), "it left its message");
    program.ends_within(Duration::from_secs(16)).await;
    std::fs::remove_file(&token_file).unwrap();
    assert_eq!(mail.mails_to("alice@example.test").len(), 1);
    assert_eq!(count("user_id = $1 AND state = 'sent'").await, 1);
    assert_eq!(count("user_id = $1 AND state = 'leased'").await, 0);
}
