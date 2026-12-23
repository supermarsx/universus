//! The gateway is told to stop while it checks a caller (WRK-005).
#![cfg(unix)] // the signal exists nowhere else

use platform_testkit::{free_port, request_text, Program, StoppingServer, TestDatabase};

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_a_request_under_way_gets_its_answer() {
    let db = TestDatabase::create().await;
    let (url, port) = (db.connection_url(), free_port());
    let mut program = Program::start(
        env!("CARGO_BIN_EXE_app-realtime-gateway"),
        &[("DATABASE_URL", &url), ("PORT", &port.to_string())],
    );
    program.listens(port).await;
    let held = db.hold("auth_sessions").await;
    // Of a session that has ended: that is known only from the table.
    let token = platform_auth::generate_session_token_with_email(
        &platform_auth::AuthConfig::from_env(),
        "1",
        "Nobody",
        None,
        "player",
        Some(1),
        &"s".repeat(43),
        1,
    )
    .unwrap();
    let bearer = format!("Bearer {token}");
    let request = request_text(
        port,
        "GET /api/realtime/channels",
        &[("authorization", &bearer)],
        "",
    );
    let mut server = StoppingServer::ask(program, port, request).await;
    held.somebody_waits().await;
    server.tell().await;
    held.release().await;
    let answer = server.end().await;
    assert!(answer.starts_with("HTTP/1.1 401"), "{answer}");
}
