//! The site is told to stop while it waits for the gateway (WRK-005).
#![cfg(unix)] // the signal exists nowhere else

use platform_testkit::{free_port, request_text, Program, StoppingServer, Upstream};

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_a_request_under_way_gets_its_answer() {
    let gateway = Upstream::start(r#"{"success":true,"data":"from the gateway"}"#).await;
    let port = free_port();
    let mut program = Program::start(
        env!("CARGO_BIN_EXE_app-web-frontend"),
        &[
            ("PORT", &port.to_string()),
            ("API_GATEWAY_URL", &gateway.url),
            ("REALTIME_GATEWAY_URL", &gateway.url),
        ],
    );
    program.listens(port).await;
    gateway.hold("/api/slow");
    let request = request_text(port, "GET /game-api/api/slow", &[], "");
    let mut server = StoppingServer::ask(program, port, request).await;
    gateway.somebody_waits().await;
    server.tell().await;
    gateway.release();
    let answer = server.end().await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.contains("from the gateway"), "{answer}");
}
