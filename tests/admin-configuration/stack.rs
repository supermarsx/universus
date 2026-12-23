//! The real services on a disposable database, for the browser test of the
//! configuration, commerce, platform and access pages:
//!
//!   cargo build --locked --bins
//!   cargo run --locked -p app-admin-web --example admin-configuration
//!
//! Needs Docker, Node.js 22 and Chrome; `browser.mjs` tells more. It starts the
//! services from the target directory, local stand-ins for Stripe, Adyen, a
//! sign-in provider and an SMS provider, and a control address for the script,
//! runs the script and removes everything.
//! `SCRIPT=a11y/run.mjs` runs another script of `tests/` instead.
//! `TWO_SHARDS=1` gives the services two databases, for
//! `SCRIPT=admin-configuration/two-shards.mjs`.
//! With `STACK_ONLY=<file>` it writes the addresses there and runs until the
//! file is removed, so the script can be started by hand.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use adapter_provider_oidc::fake::{FakeProvider, CLIENT_ID, CLIENT_SECRET};
use adapter_provider_payments::fake::{FakeAdyen, FakeStripe, SignedWebhook};
use axum::extract::{Path as Segment, State};
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use platform_testkit::{TestDatabase, TestServer};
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
    /// One of each shard, the first shard first.
    databases: Vec<tokio_postgres::Client>,
    stripe: FakeStripe,
    adyen: FakeAdyen,
    provider: FakeProvider,
    /// What the SMS provider was asked to send.
    texts: Mutex<Vec<String>>,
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
    let second = if std::env::var("TWO_SHARDS").is_ok_and(|value| value == "1") {
        // On a server of its own, like another machine.
        Some(TestServer::start().await.create_database().await)
    } else {
        None
    };
    let stripe = FakeStripe::run().await;
    let adyen = FakeAdyen::run().await;
    let provider = FakeProvider::start().await;
    let control_socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let control_url = format!("http://{}", control_socket.local_addr().unwrap());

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
    let ports: [u16; 7] = std::array::from_fn(|_| free_port());
    let [gateway, admin_api, site, game, mcp, mcp_staff, realtime] = ports;
    let local = |port: u16| format!("http://127.0.0.1:{port}");
    for (name, value) in [
        ("UNIVERSUS_ENV", "test".to_string()),
        // Only this computer: Windows asks about every program that listens to more.
        ("LISTEN_ADDRESS", "127.0.0.1".to_string()),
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
        ("OAUTH_AUTHENTIK_CLIENT_ID", CLIENT_ID.to_string()),
        ("OAUTH_AUTHENTIK_CLIENT_SECRET", CLIENT_SECRET.to_string()),
        ("OAUTH_AUTHENTIK_ISSUER", provider.base.clone()),
        (
            "OAUTH_AUTHENTIK_ALLOW_PRIVATE_ADDRESSES",
            "true".to_string(),
        ),
        ("SMS_PROVIDER_URL", format!("{control_url}/sms")),
        (
            "SMS_PROVIDER_BEARER_TOKEN",
            "account-token-of-the-test".to_string(),
        ),
        ("SMS_ACCOUNT_SID", "ACtest0001".to_string()),
        ("SMS_FROM", "+12065550100".to_string()),
        (
            "SMS_WEBHOOK_SECRET",
            "account-token-of-the-test".to_string(),
        ),
    ] {
        environment.push((name.to_string(), value));
    }
    let mut owners = String::new();
    if let Some(second) = &second {
        owners = format!(
            "shard-1={};shard-2={}",
            database.owner_url(),
            second.owner_url()
        );
        for (name, value) in [
            ("SHARD_ID", "shard-1".to_string()),
            ("DIRECTORY_DATABASE_URL", database.connection_url()),
            (
                "SHARD_DATABASES",
                format!("shard-2={}", second.connection_url()),
            ),
        ] {
            environment.push((name.to_string(), value));
        }
    }
    environment.extend(stripe.settings());
    environment.extend(adyen.settings());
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
    let token = program(&programs, "issue-service-token")
        .args(["sms-worker", "app-sms-api"])
        .args(["communications.dispatch,communications.global", "7200"])
        .envs(environment.iter().cloned())
        .env("AUTH_EXPECTED_AUDIENCE", "app-sms-api")
        .env("AUTH_TOKEN_ISSUER", "true")
        .env("UNIVERSUS_ENV", "production")
        .output()
        .unwrap();
    assert!(token.status.success(), "{token:?}");
    let token_file = logs.join("sms-worker.jwt");
    std::fs::write(&token_file, token.stdout).unwrap();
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
    // What the gateway falls back to in tests.
    let evidence_key = (
        "COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64",
        "dW5pdmVyc3VzLWxvY2FsLWV2aWRlbmNlLWtleS12MDE=",
    );
    let (mcp_port, staff_port) = (mcp.to_string(), mcp_staff.to_string());
    let mut services = Vec::new();
    if second.is_some() {
        // It keeps what the shards share the same, and moves universes.
        services.push(start(
            "app-sharding-worker",
            free_port(),
            &[
                ("SHARD_OWNER_DATABASES", &owners),
                (
                    "MIGRATION_SQL_DIR",
                    concat!(env!("CARGO_MANIFEST_DIR"), "/../../database/sql/steps"),
                ),
                ("SHARDING_WORKER_HEALTH_PORT", &free_port().to_string()),
                ("SERVER_ENDPOINT", &local(gateway)),
            ],
        ));
    }
    services.extend([
        start("app-admin-api", admin_api, &[evidence_key]),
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
        start(
            "app-web-frontend",
            game,
            &[("REALTIME_GATEWAY_URL", &local(realtime))],
        ),
        start("app-admin-web", site, &[]),
        start(
            "app-realtime-gateway",
            realtime,
            &[(
                "REALTIME_ALLOWED_ORIGINS",
                &format!("http://localhost:{game}"),
            )],
        ),
        start(
            "app-planet-worker",
            free_port(),
            &[("PLANET_WORKER_HEALTH_PORT", &free_port().to_string())],
        ),
        start(
            "app-mcp-gateway",
            mcp,
            &[("MCP_PORT", &mcp_port), ("MCP_STAFF_PORT", &staff_port)],
        ),
        start(
            "app-scheduler-worker",
            free_port(),
            &[("ANTICHEAT_INTERVAL_SECS", "5")],
        ),
        start(
            "app-sms-api",
            free_port(),
            &[
                (
                    "COMMUNICATION_SERVICE_TOKEN_FILE",
                    token_file.to_str().unwrap(),
                ),
                evidence_key,
            ],
        ),
        // Deletes old records once staff have approved it.
        start(
            "app-privacy-worker",
            free_port(),
            &[
                ("PRIVACY_WORKER_ID", "admin-configuration"),
                ("PRIVACY_WORKER_HEALTH_ADDR", "127.0.0.1:0"),
                ("PRIVACY_EXPORT_KEY_ID", "v1:browser-test"),
                (
                    "PRIVACY_EXPORT_KEY_BASE64",
                    "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
                ),
                evidence_key,
            ],
        ),
    ]);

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

    let mut databases = vec![database.client().await];
    if let Some(second) = &second {
        databases.push(second.client().await);
    }
    let control = Arc::new(Control {
        databases,
        stripe,
        adyen,
        provider,
        texts: Mutex::default(),
        gateway: local(gateway),
        programs,
        environment,
    });
    let app = Router::new()
        .route("/sql", post(sql))
        .route("/sql/:shard", post(sql_on))
        .route("/staff", post(staff))
        .route("/pay", post(pay))
        .route("/refunded", post(refunded))
        .route("/report", post(report))
        .route("/provider", post(provider_sign_in))
        .route(
            "/sms/2010-04-01/Accounts/ACtest0001/Messages.json",
            post(sms),
        )
        .route("/texts", post(texts))
        .with_state(control);
    let served = axum::Server::from_tcp(control_socket).unwrap();
    tokio::spawn(served.serve(app.into_make_service()));

    let addresses = [
        ("CONTROL_URL", control_url),
        ("API_URL", local(gateway)),
        ("ADMIN_URL", format!("http://localhost:{site}")),
        ("GAME_URL", format!("http://localhost:{game}")),
        ("MCP_URL", local(mcp)),
        ("MCP_STAFF_URL", local(mcp_staff)),
    ];
    let mut code = if let Ok(file) = std::env::var("STACK_ONLY") {
        let lines = addresses.map(|(name, value)| format!("export {name}={value}\n"));
        std::fs::write(&file, lines.concat()).unwrap();
        while Path::new(&file).exists() {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        0
    } else {
        let script = std::env::var("SCRIPT")
            .unwrap_or_else(|_| "admin-configuration/browser.mjs".to_string());
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests")
            .join(script);
        let mut node = Command::new("node")
            .arg(script)
            .envs(addresses)
            .spawn()
            .expect("node");
        let status = tokio::task::spawn_blocking(move || node.wait()).await;
        status.unwrap().unwrap().code().unwrap_or(1)
    };
    // A program that gave up on the way proves nothing.
    for Service(name, child) in &mut services {
        if let Some(status) = child.try_wait().unwrap() {
            eprintln!("{name} ended early with {status}");
            code = 1;
        }
    }
    drop(services);
    drop(database);
    drop(second);
    std::process::exit(code);
}

type Answer = (StatusCode, Json<Value>);

fn failed(error: impl std::fmt::Display) -> Answer {
    (StatusCode::BAD_REQUEST, Json(json!(error.to_string())))
}

async fn sql(State(control): State<Arc<Control>>, query: String) -> Answer {
    rows(&control.databases[0], &query).await
}

/// `/sql/2` asks the second shard.
async fn sql_on(
    State(control): State<Arc<Control>>,
    Segment(shard): Segment<usize>,
    query: String,
) -> Answer {
    match control.databases.get(shard.wrapping_sub(1)) {
        Some(database) => rows(database, &query).await,
        None => failed(format!("there is no shard {shard}")),
    }
}

/// The rows of a query, each value as text.
async fn rows(database: &tokio_postgres::Client, query: &str) -> Answer {
    match database.simple_query(query).await {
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

/// Adyen puts up its report `<name>`, which says that `<order>` was paid with
/// `<amount> <currency>`. Its notice of that never arrives.
async fn report(State(control): State<Arc<Control>>, words: String) -> Answer {
    let [name, order, amount] = words.splitn(3, ' ').collect::<Vec<_>>()[..] else {
        return failed("name, order and amount");
    };
    let line = ("Authorised", "PAYMENT000000001", "", order, "", amount);
    control.adyen.publish_report(name, &[line]);
    (StatusCode::OK, Json(json!(null)))
}

/// A person of these groups agrees at the sign-in provider.
async fn provider_sign_in(
    State(control): State<Arc<Control>>,
    Json((address, groups)): Json<(String, Vec<String>)>,
) -> Answer {
    control.provider.answers().groups = groups;
    let back = control.provider.sign_in(&address);
    let body = json!({"code": back.code, "state": back.state, "iss": back.sender});
    (StatusCode::OK, Json(body))
}

async fn sms(State(control): State<Arc<Control>>, form: String) -> Answer {
    let mut texts = control.texts.lock().unwrap();
    texts.push(form);
    let id = format!("SM{:06}", texts.len());
    (StatusCode::CREATED, Json(json!({ "sid": id })))
}

async fn texts(State(control): State<Arc<Control>>) -> Answer {
    (StatusCode::OK, Json(json!(*control.texts.lock().unwrap())))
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
