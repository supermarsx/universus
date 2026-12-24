//! `app-api-gateway player unlock`, which the command `universus` calls.

use std::sync::atomic::{AtomicU8, Ordering};

use platform_testkit::{free_port, request_text, Program, TestDatabase};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The status of a sign-in with a wrong password, each time from another address, so
/// that only the failures of the account count.
async fn guess(port: u16, name: &str) -> String {
    static NEXT: AtomicU8 = AtomicU8::new(1);
    let client = format!("192.0.2.{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let headers = [("x-forwarded-for", client.as_str())];
    let body = format!(r#"{{"email":"{name}@Example.test","password":"Wr0ng-Password-Here"}}"#);
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let request = request_text(port, "POST /api/auth/login", &headers, &body);
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    answer.split(' ').nth(1).unwrap_or_default().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_player_who_guessed_too_often_can_try_again_at_once() {
    let db = TestDatabase::create().await;
    let sql = db.client().await;
    for name in ["Locked", "Other"] {
        sql.execute(
            "INSERT INTO users (username, email, password_hash, universe_id)
             VALUES ($1::TEXT, $1::TEXT || '@example.test', '!test!', 1)",
            &[&name],
        )
        .await
        .unwrap();
    }
    let (url, port) = (db.connection_url(), free_port());
    let mut program = Program::start(
        env!("CARGO_BIN_EXE_app-api-gateway"),
        &[
            ("DATABASE_URL", &url),
            ("PORT", &port.to_string()),
            ("TRUSTED_PROXIES", "127.0.0.1"),
            // From the third failure on, the calculation would come before the block.
            ("AUTH_LOGIN_ACCOUNT_FAILURE_LIMIT", "3"),
        ],
    );
    program.listens(port).await;
    for name in ["Locked", "Other"] {
        for _ in 0..3 {
            assert_eq!(guess(port, name).await, "401", "{name}");
        }
        assert_eq!(guess(port, name).await, "429", "{name}");
    }

    let unlock = |arguments: &[&str]| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_app-api-gateway"))
            .args(arguments)
            .env("DATABASE_URL", &url)
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
        )
    };
    let (code, answer) = unlock(&["player", "unlock", "Nobody", "--json"]);
    assert_eq!(
        (code, answer.as_str()),
        (Some(1), r#"{"error":"not_found"}"#)
    );
    assert_eq!(unlock(&["player", "unlock"]).0, Some(2));
    let (code, answer) = unlock(&["player", "unlock", "Locked", "--json"]);
    assert_eq!(code, Some(0), "{answer}");
    assert_eq!(guess(port, "Locked").await, "401");
    assert_eq!(
        guess(port, "Other").await,
        "429",
        "only the one that was named"
    );
    let recorded: i64 = sql
        .query_one(
            "SELECT COUNT(*) FROM staff_audit_log
             WHERE source = 'host' AND action = 'player.sign_in_unlocked'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(recorded, 1);
}
