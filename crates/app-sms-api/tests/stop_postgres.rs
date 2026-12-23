//! The SMS service is told to stop while somebody asks it (WRK-005). That it
//! waits for a slow provider is tested with the email service, which sends with
//! the same dispatcher.
#![cfg(unix)] // the signal exists nowhere else

use platform_auth::AuthConfig;
use platform_db::{COMMUNICATION_SCOPE_AUDIT_READ, COMMUNICATION_SCOPE_GLOBAL};
use platform_testkit::{free_port, request_text, Program, StoppingServer, TestDatabase};

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_a_request_under_way_gets_its_answer() {
    let db = TestDatabase::create().await;
    let token = platform_auth::generate_service_token(
        &AuthConfig::from_env(),
        "sms-test",
        "universus",
        &[COMMUNICATION_SCOPE_AUDIT_READ, COMMUNICATION_SCOPE_GLOBAL],
        600,
    )
    .unwrap();
    let token_file = std::env::temp_dir().join(format!("{}.jwt", db.name()));
    std::fs::write(&token_file, &token).unwrap();
    let (url, port) = (db.connection_url(), free_port());
    let mut program = Program::start(
        env!("CARGO_BIN_EXE_app-sms-api"),
        &[
            ("DATABASE_URL", &url),
            ("PORT", &port.to_string()),
            (
                "COMMUNICATION_SERVICE_TOKEN_FILE",
                token_file.to_str().unwrap(),
            ),
            (
                "COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64",
                "dW5pdmVyc3VzLWxvY2FsLWV2aWRlbmNlLWtleS12MDE=",
            ),
        ],
    );
    program.listens(port).await;
    let held = db.hold("communication_outbox_events").await;
    let bearer = format!("Bearer {token}");
    let request = request_text(
        port,
        "GET /api/audit?universeId=1",
        &[("authorization", &bearer)],
        "",
    );
    let mut server = StoppingServer::ask(program, port, request).await;
    held.somebody_waits().await;
    server.tell().await;
    held.release().await;
    let answer = server.end().await;
    std::fs::remove_file(&token_file).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
}
