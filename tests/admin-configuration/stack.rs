//! The real services on a disposable database, for the browser test of the
//! configuration, commerce, platform and access pages:
//!
//!   cargo build --locked --bins
//!   cargo run --locked -p app-admin-web --example admin-configuration
//!
//! Needs Docker, Node.js 22 and Chrome; `browser.mjs` tells more. It starts the
//! services from the target directory, a local stand-in for Stripe and a
//! control address for the script, runs the script and removes everything.
//! With `STACK_ONLY=<file>` it writes the addresses there and runs until the
//! file is removed, so the script can be started by hand.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use adapter_provider_payments::fake::{FakeStripe, SignedWebhook};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tokio_postgres::SimpleQueryMessage;

const WEBHOOK_SECRET: &str = "whsec_current";

struct Service(&'static str, Child);

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.1.kill();
        let _ = self.1.wait();
    }
}

struct Control {
    database: tokio_postgres::Client,
    stripe: FakeStripe,
    gateway: String,
    programs: PathBuf,
    environment: Vec<(String, String)>,
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn program(programs: &Path, name: &str) -> Command {
    let mut command = Command::new(programs.join(name));
    for name in ["DATABASE_URL", "JWT_SECRET", "RUST_LOG", "PORT"] {
        command.env_remove(name);
    }
    command
}

#[tokio::main]
async fn main() {
    // <target>/debug/examples/<this>
    let this = std::env::current_exe().unwrap();
    let programs = this.parent().unwrap().parent().unwrap().to_path_buf();
    let database = TestDatabase::create().await;
    let stripe = FakeStripe::run().await;

    let keys = program(&programs, "auth-keygen")
        .arg("test")
        .output()
        .expect("build the services first");
    let mut environment: Vec<(String, String)> = String::from_utf8(keys.stdout)
        .unwrap()
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    let ports: [u16; 6] = std::array::from_fn(|_| free_port());
    let [gateway, admin_api, site, game, mcp, mcp_staff] = ports;
    let local = |port: u16| format!("http://127.0.0.1:{port}");
    for (name, value) in [
        ("UNIVERSUS_ENV", "test".to_string()),
        ("AUTH_ALLOW_LEGACY_HS256", "false".to_string()),
        ("AUTH_JWT_ISSUER", "https://auth.test".to_string()),
        ("DATABASE_URL", database.connection_url()),
        ("API_GATEWAY_URL", local(gateway)),
        ("ADMIN_API_URL", local(admin_api)),
        ("ADMIN_SITE_URL", format!("http://localhost:{site}")),
        ("PUBLIC_SITE_URL", format!("http://localhost:{game}")),
        ("MCP_STAFF_PUBLIC_URL", format!("{}/mcp", local(mcp_staff))),
        ("COOKIE_SECURE", "false".to_string()),
        ("TRUSTED_PROXIES", "127.0.0.1".to_string()),
        ("RUST_LOG", "info".to_string()),
    ] {
        environment.push((name.to_string(), value));
    }
    environment.extend(stripe.settings());
    // Extra settings of a run, for example those of sign-in providers.
    if let Ok(extra) = std::env::var("STACK_ENV") {
        let extra = extra.split(';').filter_map(|one| one.split_once('='));
        environment.extend(extra.map(|(name, value)| (name.to_string(), value.to_string())));
    }

    let logs = PathBuf::from(std::env::var("LOGS").unwrap_or_else(|_| {
        let place =
            std::env::temp_dir().join(format!("admin-configuration-{}", std::process::id()));
        place.to_str().unwrap().to_string()
    }));
    std::fs::create_dir_all(&logs).unwrap();
    let start = |name: &'static str, port: u16, settings: &[(&str, &str)]| {
        let log = std::fs::File::create(logs.join(format!("{name}.log"))).unwrap();
        let mut command = program(&programs, name);
        command
            .envs(environment.iter().cloned())
            .env("AUTH_EXPECTED_AUDIENCE", name)
            .env("PORT", port.to_string());
        if name != "app-api-gateway" {
            command
                .env_remove("AUTH_JWT_SIGNING_KEY_ID")
                .env_remove("AUTH_JWT_PRIVATE_KEY_BASE64");
        }
        let child = command
            .envs(settings.iter().copied())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .stdin(Stdio::null())
            .spawn()
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        Service(name, child)
    };
    let (mcp_port, staff_port) = (mcp.to_string(), mcp_staff.to_string());
    let mut services = vec![
        start("app-admin-api", admin_api, &[]),
        start(
            "app-api-gateway",
            gateway,
            &[
                ("AUTH_TOKEN_ISSUER", "true"),
                (
                    "AUTH_TOKEN_AUDIENCES",
                    "app-api-gateway,app-web-frontend,app-bot-api,app-realtime-gateway",
                ),
                (
                    "AUTH_STAFF_TOKEN_AUDIENCES",
                    "app-api-gateway,app-admin-api,app-admin-web,app-bot-api",
                ),
            ],
        ),
        start("app-web-frontend", game, &[]),
        start("app-admin-web", site, &[]),
        start(
            "app-mcp-gateway",
            mcp,
            &[("MCP_PORT", &mcp_port), ("MCP_STAFF_PORT", &staff_port)],
        ),
        start("app-scheduler-worker", free_port(), &[]),
    ];

    let http = reqwest::Client::new();
    for port in [gateway, admin_api, site, game] {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let answer = http.get(format!("{}/ready", local(port))).send().await;
            if answer.is_ok_and(|answer| answer.status().is_success()) {
                break;
            }
            for Service(name, child) in &mut services {
                if let Some(status) = child.try_wait().unwrap() {
                    let log = std::fs::read_to_string(logs.join(format!("{name}.log")));
                    panic!("{name} ended with {status}: {}", log.unwrap_or_default());
                }
            }
            assert!(Instant::now() < deadline, "port {port} is not ready");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    let control = Arc::new(Control {
        database: database.client().await,
        stripe,
        gateway: local(gateway),
        programs,
        environment,
    });
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let control_url = local(listener.local_addr().unwrap().port());
    let app = Router::new()
        .route("/sql", post(sql))
        .route("/staff", post(staff))
        .route("/pay", post(pay))
        .route("/refunded", post(refunded))
        .with_state(control);
    let served = axum::Server::from_tcp(listener).unwrap();
    tokio::spawn(served.serve(app.into_make_service()));

    let addresses = [
        ("CONTROL_URL", control_url),
        ("API_URL", local(gateway)),
        ("ADMIN_URL", format!("http://localhost:{site}")),
        ("GAME_URL", format!("http://localhost:{game}")),
        ("MCP_URL", local(mcp)),
        ("MCP_STAFF_URL", local(mcp_staff)),
    ];
    let code = if let Ok(file) = std::env::var("STACK_ONLY") {
        let lines = addresses.map(|(name, value)| format!("export {name}={value}\n"));
        std::fs::write(&file, lines.concat()).unwrap();
        while Path::new(&file).exists() {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        0
    } else {
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/admin-configuration/browser.mjs");
        let mut node = Command::new("node")
            .arg(script)
            .envs(addresses)
            .spawn()
            .expect("node");
        let status = tokio::task::spawn_blocking(move || node.wait()).await;
        status.unwrap().unwrap().code().unwrap_or(1)
    };
    drop(services);
    drop(database);
    std::process::exit(code);
}

type Answer = (StatusCode, Json<Value>);

fn failed(error: impl std::fmt::Display) -> Answer {
    (StatusCode::BAD_REQUEST, Json(json!(error.to_string())))
}

/// The rows of a query, each value as text.
async fn sql(State(control): State<Arc<Control>>, query: String) -> Answer {
    match control.database.simple_query(&query).await {
        Err(error) => failed(format!("{error}: {:?}", error.as_db_error())),
        Ok(messages) => {
            let rows: Vec<Vec<Option<&str>>> = messages
                .iter()
                .filter_map(|message| match message {
                    SimpleQueryMessage::Row(row) => {
                        Some((0..row.len()).map(|column| row.get(column)).collect())
                    }
                    _ => None,
                })
                .collect();
            (StatusCode::OK, Json(json!(rows)))
        }
    }
}

/// `app-admin-api staff ...`, as somebody on the server runs it.
async fn staff(State(control): State<Arc<Control>>, Json(words): Json<Vec<String>>) -> Answer {
    let mut command = program(&control.programs, "app-admin-api");
    command
        .envs(control.environment.iter().cloned())
        .env_remove("AUTH_JWT_SIGNING_KEY_ID")
        .env_remove("AUTH_JWT_PRIVATE_KEY_BASE64")
        .arg("staff")
        .args(words);
    let output = tokio::task::spawn_blocking(move || command.output()).await;
    match output.unwrap() {
        Ok(output) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout);
            (StatusCode::OK, Json(json!(text)))
        }
        other => failed(format!("{other:?}")),
    }
}

fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    since.as_secs() as i64
}

/// Pays a checkout at the stand-in, which then tells the game.
async fn pay(State(control): State<Arc<Control>>, session: String) -> Answer {
    control.stripe.finish(&session, "paid", "succeeded");
    let kind = "checkout.session.completed";
    let stripe = &control.stripe;
    let notice = stripe.session_event(kind, &session, WEBHOOK_SECRET, now());
    tell(&control, notice).await
}

/// The bank has carried out `<payment> <refund>`; the stand-in tells the game.
async fn refunded(State(control): State<Arc<Control>>, names: String) -> Answer {
    let Some((payment, refund)) = names.split_once(' ') else {
        return failed("payment and refund");
    };
    control.stripe.set_refund_status(refund, "succeeded");
    let stripe = &control.stripe;
    let notice = stripe.payment_event("refund.updated", payment, WEBHOOK_SECRET, now());
    tell(&control, notice).await
}

async fn tell(control: &Control, notice: SignedWebhook) -> Answer {
    let address = format!("{}/api/webhooks/payments/stripe", control.gateway);
    let mut request = reqwest::Client::new().post(address);
    for (name, value) in notice.request().headers {
        request = request.header(name.as_str(), value.as_bytes());
    }
    match request.body(notice.request().body.to_vec()).send().await {
        Ok(answer) => (StatusCode::OK, Json(json!(answer.status().as_u16()))),
        Err(error) => failed(error),
    }
}
