//! The admin site is told to stop while somebody signs in (WRK-005).
#![cfg(unix)] // the signal exists nowhere else

use platform_testkit::{free_port, request_text, Program, StoppingServer, Upstream};

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_a_request_under_way_gets_its_answer() {
    let digest: String = platform_auth::site_slug_digest("the-secret-address")
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let services = Upstream::start(&format!(
        r#"{{"success":true,"data":{{"digest":"{digest}"}}}}"#
    ))
    .await;
    let port = free_port();
    let site = format!("http://localhost:{port}");
    let mut program = Program::start(
        env!("CARGO_BIN_EXE_app-admin-web"),
        &[
            ("PORT", &port.to_string()),
            ("ADMIN_SITE_URL", &site),
            ("ADMIN_API_URL", &services.url),
            ("API_GATEWAY_URL", &services.url),
        ],
    );
    program.listens(port).await;
    services.hold("/api/auth/login");
    let request = request_text(
        port,
        "POST /the-secret-address/api/auth/login",
        &[("origin", &site), ("sec-fetch-site", "same-origin")],
        r#"{"email":"staff@example.test","password":"Str0ng-Commander-Password"}"#,
    );
    let mut server = StoppingServer::ask(program, port, request).await;
    services.somebody_waits().await;
    server.tell().await;
    services.release();
    let answer = server.end().await;
    assert!(answer.starts_with("HTTP/1.1 "), "{answer}");
    assert!(!answer.starts_with("HTTP/1.1 404"), "{answer}");
}
