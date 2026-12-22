//! From the form on the site to the link in the message and back, with the
//! real service process and a mail server on this machine.

mod support;

use platform_auth::{ActionTokenKey, AuthConfig};
use platform_db::{COMMUNICATION_SCOPE_DISPATCH, COMMUNICATION_SCOPE_GLOBAL};
use serde_json::json;
use support::{turn, MailServer, Site, PASSWORD};
use tokio::process::{Child, Command};

const NEW_PASSWORD: &str = "AnotherHorse2";

struct Service {
    process: Child,
    token_file: std::path::PathBuf,
    log_file: std::path::PathBuf,
}

impl Drop for Service {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!(
                "{}",
                std::fs::read_to_string(&self.log_file).unwrap_or_default()
            );
        }
        let _ = std::fs::remove_file(&self.token_file);
        let _ = std::fs::remove_file(&self.log_file);
    }
}

impl Service {
    /// The environment that Compose gives the service.
    fn start(site: &Site, mail: &MailServer) -> Self {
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
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let log_file = token_file.with_extension("log");
        let log = std::fs::File::create(&log_file).unwrap();
        let process = Command::new(env!("CARGO_BIN_EXE_app-email-worker"))
            .env("DATABASE_URL", site.db.connection_url())
            .env("COMMUNICATION_SERVICE_TOKEN_FILE", &token_file)
            // What the gateway falls back to in tests.
            .env(
                "COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64",
                "dW5pdmVyc3VzLWxvY2FsLWV2aWRlbmNlLWtleS12MDE=",
            )
            .env("EMAIL_PROVIDER_URL", mail.url())
            .env("EMAIL_FROM", "Universus <no-reply@universus.test>")
            .env("EMAIL_WORKER_POLL_MILLIS", "100")
            .env("EMAIL_WORKER_HEALTH_PORT", port.to_string())
            .env("RUST_LOG", "trace")
            .env("NO_COLOR", "1")
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        Self {
            process,
            token_file,
            log_file,
        }
    }

    /// Stops the service and returns everything it wrote.
    async fn log(mut self) -> String {
        self.process.kill().await.unwrap();
        std::fs::read_to_string(&self.log_file).unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn links_in_messages_work_and_the_database_never_holds_their_tokens() {
    let _turn = turn().await;
    let site = Site::open().await;
    let mail = MailServer::start().await;
    let service = Service::start(&site, &mail);
    let mut tokens = Vec::new();

    // Registration: verify the address.
    let user_id = site.register("Alice").await;
    let message = mail.wait("alice@example.test", 1).await;
    assert_eq!(message.subject(), "Confirm your email address");
    assert_eq!(message.headers["auto-submitted"], "auto-generated");
    assert!(message.html.contains("Hello Alice,"));
    let token = site
        .open_link(&message.link(&site.url), "verify-email")
        .await;
    let verified = "SELECT COUNT(*) FROM users WHERE username = 'Alice' AND email_verified";
    assert_eq!(site.count(verified).await, 0);
    let (status, body) = site
        .post("/api/auth/email/verify", json!({"token": token}))
        .await;
    assert_eq!((status, site.count(verified).await), (200, 1), "{body}");
    tokens.push(token);

    // Forgotten password, in the language of the player.
    site.sql
        .execute(
            "UPDATE users SET language = 'de-DE' WHERE id = $1",
            &[&user_id],
        )
        .await
        .unwrap();
    let (status, _) = site
        .post(
            "/api/auth/password/forgot",
            json!({"email": "alice@example.test"}),
        )
        .await;
    assert_eq!(status, 202);
    let message = mail.wait("alice@example.test", 2).await;
    assert!(message.html.contains("<html lang=\"de-DE\">"));
    let token = site
        .open_link(&message.link(&site.url), "reset-password")
        .await;
    let reset = json!({"token": token, "password": NEW_PASSWORD});
    let (status, body) = site.post("/api/auth/password/reset", reset.clone()).await;
    assert_eq!(status, 200, "{body}");
    let (status, _) = site.post("/api/auth/password/reset", reset).await;
    assert!(status >= 400, "a link works once");
    tokens.push(token);
    assert_eq!(site.login("alice@example.test", PASSWORD).await, Err(401));
    let session = site
        .login("alice@example.test", NEW_PASSWORD)
        .await
        .unwrap();
    let notice = mail.wait("alice@example.test", 3).await;
    assert!(!notice.text.contains("#token="));

    // Change of address: confirm at the new one, undo at the old one.
    let (status, body) = site
        .call(
            "POST",
            "/api/auth/email/change",
            Some(&session),
            json!({"email": "alice.new@example.test", "password": NEW_PASSWORD}),
        )
        .await;
    assert!(status < 300, "{status} {body}");
    let message = mail.wait("alice.new@example.test", 1).await;
    let token = site
        .open_link(&message.link(&site.url), "confirm-email")
        .await;
    let (status, body) = site
        .post("/api/auth/email/confirm", json!({"token": token}))
        .await;
    assert_eq!(status, 200, "{body}");
    tokens.push(token);
    site.login("alice.new@example.test", NEW_PASSWORD)
        .await
        .unwrap();
    let message = mail.wait("alice@example.test", 4).await;
    let token = site.open_link(&message.link(&site.url), "undo-email").await;
    let (status, body) = site
        .post("/api/auth/email/undo", json!({"token": token}))
        .await;
    assert_eq!(status, 200, "{body}");
    tokens.push(token);
    assert_eq!(
        site.count("SELECT COUNT(*) FROM users WHERE email = 'alice@example.test'")
            .await,
        1
    );

    // No token in any table, and nothing personal in the log.
    let dump = site.dump().await;
    let log = service.log().await;
    assert!(dump.contains("alice@example.test") && log.contains("message handled"));
    assert_eq!(tokens.len(), 4);
    for token in &tokens {
        assert!(!dump.contains(token.as_str()), "token in the database");
        assert!(!log.contains(token.as_str()), "token in the log");
    }
    for private in ["alice", "Alice", "example.test", "password:", "Hello"] {
        assert!(!log.contains(private), "{private} in the log:\n{log}");
    }
    // The database does hold the event ids, which are worth nothing alone.
    let guess = ActionTokenKey::new(vec![0; 32]).unwrap();
    for row in site
        .sql
        .query("SELECT purpose, event_id FROM auth_action_tokens", &[])
        .await
        .unwrap()
    {
        let forged = guess.token(row.get(0), row.get(1)).to_string();
        assert!(!tokens.contains(&forged) && !tokens.contains(&row.get::<_, String>(1)));
    }
}
