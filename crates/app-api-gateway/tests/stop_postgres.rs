//! The gateway is told to stop while somebody signs in (WRK-005).
#![cfg(unix)] // the signal exists nowhere else

use platform_testkit::{free_port, request_text, Program, StoppingServer, TestDatabase};

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_a_request_under_way_gets_its_answer() {
    let db = TestDatabase::create().await;
    let (url, port) = (db.connection_url(), free_port());
    let mut program = Program::start(
        env!("CARGO_BIN_EXE_app-api-gateway"),
        &[("DATABASE_URL", &url), ("PORT", &port.to_string())],
    );
    program.listens(port).await;
    let held = db.hold("users").await;
    let request = request_text(
        port,
        "POST /api/auth/login",
        &[],
        r#"{"email":"nobody@example.test","password":"Str0ng-Commander-Password"}"#,
    );
    let mut server = StoppingServer::ask(program, port, request).await;
    held.somebody_waits().await;
    server.tell().await;
    held.release().await;
    let answer = server.end().await;
    assert!(answer.starts_with("HTTP/1.1 401"), "{answer}");
}
