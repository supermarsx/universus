//! The MCP servers are told to stop while an assistant asks (WRK-005).
#![cfg(unix)] // the signal exists nowhere else

mod support;

use platform_testkit::{free_port, request_text, Program, StoppingServer, TestDatabase};
use support::player_token;
use support::signed_in::sign_in;

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_a_request_under_way_gets_its_answer() {
    let db = TestDatabase::create().await;
    let anna = sign_in(&db, "Anna", "player").await;
    let token = player_token(&db.database(), anna.id, 1).await;
    let (url, port) = (db.connection_url(), free_port());
    let mut program = Program::start(
        env!("CARGO_BIN_EXE_app-mcp-gateway"),
        &[
            ("DATABASE_URL", &url),
            ("MCP_PORT", &port.to_string()),
            ("MCP_STAFF_PORT", &free_port().to_string()),
        ],
    );
    program.listens(port).await;
    let held = db.hold("mcp_tokens").await;
    let bearer = format!("Bearer {token}");
    let request = request_text(
        port,
        "POST /mcp",
        &[
            ("authorization", &bearer),
            ("accept", "application/json, text/event-stream"),
        ],
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"by-hand","version":"1"}}}"#,
    );
    let mut server = StoppingServer::ask(program, port, request).await;
    held.somebody_waits().await;
    server.tell().await;
    held.release().await;
    let answer = server.end().await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.contains("serverInfo"), "{answer}");
}
