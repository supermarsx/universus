//! The bot API is told to stop while bots play (WRK-005).
#![cfg(unix)] // the signal exists nowhere else

use platform_testkit::{free_port, request_text, Program, StoppingServer, TestDatabase};

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_the_turns_under_way_are_finished() {
    let db = TestDatabase::create().await;
    let (url, port) = (db.connection_url(), free_port());
    let mut program = Program::start(
        env!("CARGO_BIN_EXE_app-bot-api"),
        &[("DATABASE_URL", &url), ("PORT", &port.to_string())],
    );
    program.listens(port).await;
    let token = platform_auth::generate_service_token(
        &platform_auth::AuthConfig::from_env(),
        "app-bot-worker-test",
        "universus",
        &["bot.process"],
        3_600,
    )
    .unwrap();
    let held = db.hold("bots").await;
    let bearer = format!("Bearer {token}");
    let request = request_text(
        port,
        "POST /api/admin/bots/process-all",
        &[("authorization", &bearer)],
        "",
    );
    let mut server = StoppingServer::ask(program, port, request).await;
    held.somebody_waits().await;
    server.tell().await;
    held.release().await;
    let answer = server.end().await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
}
