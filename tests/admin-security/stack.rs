//! The real services as processes of their own, with the token audiences of a
//! deployment, on one test database. The admin site runs on its own port and on
//! that of the player site at the same time.

use std::collections::HashMap;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use platform_testkit::TestDatabase;
use reqwest::{Method, Response, StatusCode};
use serde_json::{json, Value};

pub const PASSWORD: &str = "Str0ng-Commander-Password";

/// Directory of the service binaries, built from the current sources.
fn binaries() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let status = Command::new(env!("CARGO"))
            .current_dir(root)
            .args(["build", "--quiet", "--locked", "--bins"])
            .args(["-p", "app-api-gateway", "-p", "app-admin-api"])
            .args(["-p", "app-web-frontend", "-p", "app-admin-web"])
            .args(["-p", "platform-auth"])
            .status()
            .expect("cargo");
        assert!(status.success(), "the services do not compile");
        let test = std::env::current_exe().unwrap();
        // <target>/debug/deps/<test>
        test.parent().unwrap().parent().unwrap().to_path_buf()
    })
}

fn program(name: &str) -> Command {
    let mut command = Command::new(binaries().join(name));
    for name in ["DATABASE_URL", "JWT_SECRET", "RUST_LOG", "PORT"] {
        command.env_remove(name);
    }
    command
}

/// Below the ports that the system gives to outgoing connections: one of those
/// can be taken again before the service has started.
fn free_port() -> u16 {
    use std::hash::{BuildHasher, Hasher, RandomState};
    static FIRST: OnceLock<u64> = OnceLock::new();
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let first = *FIRST.get_or_init(|| RandomState::new().build_hasher().finish() % 12_000);
    (0..12_000)
        .map(|_| u64::from(NEXT.fetch_add(1, Ordering::Relaxed)))
        .map(|step| 20_000 + ((first + step) % 12_000) as u16)
        // Windows gives out 0.0.0.0 although another program has 127.0.0.1, and
        // that one would get our requests.
        .find(|port| {
            ["127.0.0.1", "0.0.0.0"]
                .iter()
                .all(|address| TcpListener::bind((*address, *port)).is_ok())
        })
        .expect("a free port")
}

struct Service {
    process: Child,
    log: PathBuf,
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = std::fs::remove_file(&self.log);
    }
}

/// One way to reach the admin site.
#[derive(Clone)]
pub struct Site {
    pub mode: &'static str,
    pub port: u16,
}

impl Site {
    /// What a browser shows, and sends as Host.
    pub fn host(&self) -> String {
        format!("localhost:{}", self.port)
    }

    pub fn origin(&self) -> String {
        format!("http://{}", self.host())
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }
}

pub struct Stack {
    pub db: TestDatabase,
    pub sql: tokio_postgres::Client,
    pub http: reqwest::Client,
    pub gateway: String,
    pub admin_api: String,
    pub own: Site,
    pub shared: Site,
    environment: Vec<(String, String)>,
    // After the database client, before the database goes.
    services: Vec<Service>,
}

impl Stack {
    pub async fn start() -> Self {
        let db = TestDatabase::create().await;
        let sql = db.client().await;
        let keys = program("auth-keygen").arg("test").output().unwrap();
        let mut environment: Vec<(String, String)> = String::from_utf8(keys.stdout)
            .unwrap()
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        let ports: [u16; 4] = std::array::from_fn(|_| free_port());
        let [gateway, admin_api, own, shared] = ports;
        let local = |port: u16| format!("http://127.0.0.1:{port}");
        for (name, value) in [
            ("UNIVERSUS_ENV", "test".to_string()),
            ("AUTH_ALLOW_LEGACY_HS256", "false".to_string()),
            ("AUTH_JWT_ISSUER", "https://auth.test".to_string()),
            ("DATABASE_URL", db.connection_url()),
            ("API_GATEWAY_URL", local(gateway)),
            ("ADMIN_API_URL", local(admin_api)),
            ("ADMIN_SITE_URL", format!("http://localhost:{own}")),
            ("PUBLIC_SITE_URL", format!("http://localhost:{shared}")),
            ("ADMIN_SITE_SHARED_PORT", "true".to_string()),
            ("COOKIE_SECURE", "false".to_string()),
            (
                "ACCESSIBILITY_EMAIL",
                "access@universus.example".to_string(),
            ),
            ("RUST_LOG", "debug".to_string()),
        ] {
            environment.push((name.to_string(), value));
        }
        let mut stack = Self {
            db,
            sql,
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(30))
                .build()
                .unwrap(),
            gateway: local(gateway),
            admin_api: local(admin_api),
            own: Site {
                mode: "own port",
                port: own,
            },
            shared: Site {
                mode: "shared port",
                port: shared,
            },
            environment,
            services: Vec::new(),
        };
        stack.run(
            "app-admin-api",
            admin_api,
            &[
                ("TRUSTED_PROXIES", "127.0.0.1"),
                // Of these tests only, for a failed message that is queued again.
                (
                    "COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64",
                    "dGVzdC1vbmx5LWV2aWRlbmNlLWtleS0zMi1ieXRlcyE=",
                ),
            ],
        );
        stack.run(
            "app-api-gateway",
            gateway,
            &[
                ("TRUSTED_PROXIES", "127.0.0.1"),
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
        );
        stack.run("app-web-frontend", shared, &[]);
        stack.run("app-admin-web", own, &[]);
        for port in ports {
            stack.wait_for(&format!("{}/ready", local(port))).await;
        }
        // The player site is ready without the admin site.
        let slug = stack.slug();
        let deadline = Instant::now() + Duration::from_secs(20);
        while stack.open(&stack.shared, &format!("/{slug}/alive")).await != StatusCode::NO_CONTENT {
            assert!(
                Instant::now() < deadline,
                "no admin site on the shared port"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        stack
    }

    fn run(&mut self, name: &'static str, port: u16, settings: &[(&str, &str)]) {
        let log = std::env::temp_dir().join(format!("{name}-{port}-{}.log", std::process::id()));
        let file = std::fs::File::create(&log).unwrap();
        let mut command = program(name);
        command
            .envs(self.environment.iter().cloned())
            .env("AUTH_EXPECTED_AUDIENCE", name)
            .env("PORT", port.to_string());
        if name != "app-api-gateway" {
            command
                .env_remove("AUTH_JWT_SIGNING_KEY_ID")
                .env_remove("AUTH_JWT_PRIVATE_KEY_BASE64");
        }
        let process = command
            .envs(settings.iter().copied())
            .stdout(file.try_clone().unwrap())
            .stderr(file)
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        self.services.push(Service { process, log });
    }

    async fn wait_for(&mut self, url: &str) {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if let Ok(answer) = self.http.get(url).send().await {
                if answer.status().is_success() {
                    return;
                }
            }
            for service in &mut self.services {
                if let Some(status) = service.process.try_wait().unwrap() {
                    let log = std::fs::read_to_string(&service.log).unwrap_or_default();
                    panic!("a service ended with {status}: {log}");
                }
            }
            assert!(
                Instant::now() < deadline,
                "{url} is not ready\n{}",
                self.logs()
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Everything the services have printed so far.
    pub fn logs(&self) -> String {
        self.services
            .iter()
            .map(|service| {
                String::from_utf8_lossy(&std::fs::read(&service.log).unwrap()).into_owned()
            })
            .collect()
    }

    pub fn sites(&self) -> [&Site; 2] {
        [&self.own, &self.shared]
    }

    /// Runs `app-admin-api staff ...` on the host.
    pub fn staff_command(&self, arguments: &[&str]) -> String {
        let output = program("app-admin-api")
            .envs(self.environment.iter().cloned())
            .env_remove("AUTH_JWT_SIGNING_KEY_ID")
            .env_remove("AUTH_JWT_PRIVATE_KEY_BASE64")
            .arg("staff")
            .args(arguments)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    /// The secret address, from the only place that shows it.
    pub fn slug(&self) -> String {
        slug_in(&self.staff_command(&["address"]))
    }

    pub async fn open(&self, site: &Site, path: &str) -> StatusCode {
        self.send(site, Method::GET, path, &[], None).await.status()
    }

    /// Sends exactly this. A `host` header replaces the usual one.
    pub async fn send(
        &self,
        site: &Site,
        method: Method,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Response {
        let host = site.host();
        let mut request = self.http.request(method, site.url(path));
        if !headers.iter().any(|(name, _)| *name == "host") {
            request = request.header("host", host);
        }
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        if let Some(body) = body {
            request = request
                .header("content-type", "application/json")
                .body(body.to_string());
        }
        request.send().await.unwrap()
    }

    /// A player with a password, and the id of the account.
    pub async fn register(&self, name: &str) -> i32 {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let id = COUNT.fetch_add(1, Ordering::Relaxed);
        let address = email(name);
        let body = platform_testkit::sign_up_body(name, &address, PASSWORD);
        let (status, answer) = platform_testkit::solving_challenges(body, |body| async move {
            let answer = self
                .http
                .post(format!("{}/api/auth/register", self.gateway))
                // Few accounts may come from one address.
                .header(
                    "x-forwarded-for",
                    format!("198.18.{}.{}", id / 250, id % 250 + 1),
                )
                .header("content-type", "application/json")
                .body(body.to_string())
                .send()
                .await
                .unwrap();
            (answer.status(), json_of(answer).await)
        })
        .await;
        assert!(status.is_success(), "{answer}");
        self.sql
            .query_one("SELECT id FROM users WHERE username = $1", &[&name])
            .await
            .unwrap()
            .get(0)
    }

    /// Authenticator codes work once. Lets the current one work again.
    pub async fn fresh_code(&self, secret: &[u8]) -> String {
        self.sql
            .execute("UPDATE auth_second_factors SET last_used_step = 0", &[])
            .await
            .unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        platform_auth::totp_code(secret, now.as_secs() as i64 / 30)
    }

    /// A staff member on the admin site, with every step done over HTTP.
    pub async fn staff_member(&self, site: &Site, name: &str, role: &str) -> Staff {
        let id = self.register(name).await;
        self.db.grant_staff_role(id, role).await;
        let slug = self.slug();
        let mut browser = Browser::new(site, &slug);
        let answer = browser.sign_in(self, name, None).await;
        assert_eq!(answer.0, StatusCode::OK, "{}", answer.1);
        let secret = browser.enrol(self).await;
        let code = code_in(&self.staff_command(&["code", name]));
        let answer = browser
            .post(
                self,
                "/api/admin/session/activation",
                json!({ "code": code }),
            )
            .await;
        assert_eq!(answer.0, StatusCode::OK, "{}", answer.1);
        browser.confirm(self, &secret).await;
        let answer = browser.post(self, "/api/admin/session", Value::Null).await;
        assert_eq!(answer.0, StatusCode::OK, "{}", answer.1);
        let (status, page) = browser.page(self, "").await;
        assert_eq!(status, StatusCode::OK, "{page}");
        Staff {
            id,
            browser,
            secret,
        }
    }
}

pub struct Staff {
    pub id: i32,
    pub browser: Browser,
    pub secret: Vec<u8>,
}

/// A browser at the admin site: sends what a page of the site would send, and
/// keeps the cookies.
#[derive(Clone)]
pub struct Browser {
    pub site: Site,
    pub slug: String,
    pub cookies: HashMap<String, String>,
}

impl Browser {
    pub fn new(site: &Site, slug: &str) -> Self {
        Self {
            site: site.clone(),
            slug: slug.to_string(),
            cookies: HashMap::new(),
        }
    }

    pub fn cookie(&self) -> String {
        self.cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub fn token(&self) -> &str {
        &self.cookies["universus_staff"]
    }

    pub async fn page(&self, stack: &Stack, path: &str) -> (StatusCode, String) {
        let path = format!("/{}{path}", self.slug);
        let cookie = self.cookie();
        let answer = stack
            .send(&self.site, Method::GET, &path, &[("cookie", &cookie)], None)
            .await;
        (answer.status(), answer.text().await.unwrap())
    }

    pub async fn call(
        &mut self,
        stack: &Stack,
        method: Method,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let path = format!("/{}{path}", self.slug);
        let (cookie, origin) = (self.cookie(), self.site.origin());
        let headers = [
            ("cookie", cookie.as_str()),
            ("origin", &origin),
            ("sec-fetch-site", "same-origin"),
            ("sec-fetch-mode", "cors"),
            ("sec-fetch-dest", "empty"),
        ];
        let body = Some(&body).filter(|body| !body.is_null());
        let answer = stack.send(&self.site, method, &path, &headers, body).await;
        for cookie in answer.headers().get_all("set-cookie") {
            let pair = cookie.to_str().unwrap().split(';').next().unwrap();
            let (name, value) = pair.split_once('=').unwrap();
            if value.is_empty() {
                self.cookies.remove(name);
            } else {
                self.cookies.insert(name.to_string(), value.to_string());
            }
        }
        (answer.status(), json_of(answer).await)
    }

    pub async fn post(&mut self, stack: &Stack, path: &str, body: Value) -> (StatusCode, Value) {
        self.call(stack, Method::POST, path, body).await
    }

    pub async fn sign_in(
        &mut self,
        stack: &Stack,
        name: &str,
        code: Option<String>,
    ) -> (StatusCode, Value) {
        let body = json!({ "email": email(name), "password": PASSWORD, "code": code });
        self.send_sign_in(stack, body).await
    }

    /// Solves the challenge that follows on failed tries.
    pub async fn send_sign_in(&mut self, stack: &Stack, mut body: Value) -> (StatusCode, Value) {
        loop {
            let answer = self.post(stack, "/api/auth/login", body.clone()).await;
            if answer.1["code"] != "challenge_required" {
                return answer;
            }
            let challenge = answer.1["challenge"].clone();
            body["challenge"] =
                tokio::task::spawn_blocking(move || platform_testkit::solve_challenge(&challenge))
                    .await
                    .unwrap();
        }
    }

    /// Turns on a second factor and returns its secret.
    pub async fn enrol(&mut self, stack: &Stack) -> Vec<u8> {
        let password = json!({ "password": PASSWORD });
        let (status, answer) = self
            .post(stack, "/api/auth/second-factor/enrolment", password)
            .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let secret = base32(answer["data"]["secret"].as_str().unwrap());
        let code = json!({ "code": stack.fresh_code(&secret).await });
        let (status, answer) = self
            .post(stack, "/api/auth/second-factor/confirmation", code)
            .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(!answer["data"]["recoveryCodes"]
            .as_array()
            .unwrap()
            .is_empty());
        secret
    }

    /// Gives password and code again.
    pub async fn confirm(&mut self, stack: &Stack, secret: &[u8]) {
        let body = json!({ "password": PASSWORD, "code": stack.fresh_code(secret).await });
        let (status, answer) = self.post(stack, "/api/auth/step-up", body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
}

pub fn email(name: &str) -> String {
    format!("{}@example.test", name.to_lowercase())
}

pub async fn json_of(answer: Response) -> Value {
    let text = answer.text().await.unwrap();
    serde_json::from_str(&text).unwrap_or(Value::String(text))
}

/// The address in the output of a host command.
pub fn slug_in(output: &str) -> String {
    output
        .split(|byte: char| !byte.is_ascii_alphanumeric())
        .find(|word| {
            word.len() == 32
                && word
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || (b'2'..=b'7').contains(&byte))
        })
        .unwrap_or_else(|| panic!("no address in {output}"))
        .to_string()
}

fn code_in(output: &str) -> String {
    let after = output.split("once:").nth(1).expect("a code");
    after.split_whitespace().next().unwrap().to_string()
}

fn base32(text: &str) -> Vec<u8> {
    let (mut bits, mut value, mut bytes) = (0, 0_u32, Vec::new());
    for letter in text.bytes().filter(|byte| !b" =".contains(byte)) {
        let digit = match letter {
            b'A'..=b'Z' => letter - b'A',
            b'2'..=b'7' => letter - b'2' + 26,
            _ => panic!("not base32: {text}"),
        };
        value = (value << 5 | u32::from(digit)) & 0xffff;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push((value >> bits) as u8);
        }
    }
    bytes
}
