//! A mail server on this machine that keeps what it gets, and the site with its
//! gateway in front of a disposable database.
#![allow(dead_code)]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::auth_guard::with_client_address;
use app_api_gateway::routes::build_router_with_dependencies;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use platform_auth::TrustedProxies;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex as TurnLock, MutexGuard};

pub const PASSWORD: &str = "CorrectHorse1";

/// Settings are process-wide, so tests that use them take turns.
pub async fn turn() -> MutexGuard<'static, ()> {
    static TURN: OnceLock<TurnLock<()>> = OnceLock::new();
    let turn = TURN.get_or_init(TurnLock::default).lock().await;
    for (name, value) in [
        ("UNIVERSUS_ENV", "test"),
        ("JWT_SECRET", "integration-only-jwt-secret"),
        ("AUTH_ALLOW_LEGACY_HS256", "true"),
        (
            "AUTH_ACTION_TOKEN_KEY",
            "a key of the end-to-end test, 32 bytes",
        ),
        ("TRUSTED_PROXIES", "127.0.0.1"),
    ] {
        std::env::set_var(name, value);
    }
    turn
}

// ---------------------------------------------------------------------------
// Mail server
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Mail {
    pub to: String,
    pub headers: HashMap<String, String>,
    pub text: String,
    pub html: String,
}

impl Mail {
    pub fn subject(&self) -> &str {
        &self.headers["subject"]
    }

    /// The first address in the plain text that starts with the site.
    pub fn link(&self, site: &str) -> String {
        self.text
            .split_whitespace()
            .find(|word| word.starts_with(site))
            .unwrap_or_else(|| panic!("no link in {}", self.text))
            .to_string()
    }
}

/// What the server does with the next messages for an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behaviour {
    /// Answers after a time.
    Slow(Duration),
    /// Refuses the receiver with this answer.
    Refuse(&'static str),
    /// Takes the message and closes the connection without an answer.
    TakeAndVanish,
}

#[derive(Clone, Default)]
pub struct MailServer {
    pub mails: Arc<Mutex<Vec<Mail>>>,
    behaviour: Arc<Mutex<HashMap<String, Behaviour>>>,
    port: u16,
}

impl MailServer {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = Self {
            port: listener.local_addr().unwrap().port(),
            ..Self::default()
        };
        let accepting = server.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let server = accepting.clone();
                tokio::spawn(async move {
                    let _ = server.talk(stream).await;
                });
            }
        });
        server
    }

    pub fn url(&self) -> String {
        format!("smtp+insecure://127.0.0.1:{}", self.port)
    }

    pub fn set(&self, address: &str, behaviour: Option<Behaviour>) {
        let mut all = self.behaviour.lock().unwrap();
        match behaviour {
            Some(behaviour) => all.insert(address.to_string(), behaviour),
            None => all.remove(address),
        };
    }

    pub fn mails_to(&self, address: &str) -> Vec<Mail> {
        let mails = self.mails.lock().unwrap();
        mails
            .iter()
            .filter(|mail| mail.to == address)
            .cloned()
            .collect()
    }

    /// Waits for the `count`th message to an address.
    pub async fn wait(&self, address: &str, count: usize) -> Mail {
        for _ in 0..300 {
            if let Some(mail) = self.mails_to(address).into_iter().nth(count - 1) {
                return mail;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("no message number {count} to {address}");
    }

    async fn talk(&self, stream: TcpStream) -> std::io::Result<()> {
        let mut stream = BufReader::new(stream);
        stream.write_all(b"220 fake ESMTP\r\n").await?;
        let mut to = String::new();
        loop {
            let mut line = String::new();
            if stream.read_line(&mut line).await? == 0 {
                return Ok(());
            }
            let command = line.trim_end().to_string();
            let behaviour = self.behaviour.lock().unwrap().get(&to).copied();
            let upper = command.to_ascii_uppercase();
            let answer: String = if upper.starts_with("EHLO") {
                "250-fake\r\n250 8BITMIME".into()
            } else if upper.starts_with("RCPT TO:") {
                to = command[8..].trim().trim_matches(['<', '>']).to_string();
                match self.behaviour.lock().unwrap().get(&to) {
                    Some(Behaviour::Refuse(answer)) => (*answer).into(),
                    _ => "250 OK".into(),
                }
            } else if upper == "DATA" {
                stream.write_all(b"354 Go on\r\n").await?;
                let mut lines = Vec::new();
                loop {
                    let mut line = String::new();
                    if stream.read_line(&mut line).await? == 0 {
                        return Ok(());
                    }
                    let line = line.trim_end_matches(['\r', '\n']);
                    if line == "." {
                        break;
                    }
                    lines.push(line.strip_prefix('.').unwrap_or(line).to_string());
                }
                if let Some(Behaviour::Slow(time)) = behaviour {
                    tokio::time::sleep(time).await;
                }
                self.mails
                    .lock()
                    .unwrap()
                    .push(parse(&to, &lines.join("\n")));
                if behaviour == Some(Behaviour::TakeAndVanish) {
                    return Ok(());
                }
                "250 taken".into()
            } else if upper == "QUIT" {
                stream.write_all(b"221 Bye\r\n").await?;
                return Ok(());
            } else {
                "250 OK".into()
            };
            stream.write_all(format!("{answer}\r\n").as_bytes()).await?;
        }
    }
}

fn split_headers(text: &str) -> (HashMap<String, String>, &str) {
    let (head, body) = text.split_once("\n\n").unwrap_or((text, ""));
    let unfolded = head.replace("\n ", " ").replace("\n\t", " ");
    let headers = unfolded
        .lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_string()))
        .collect();
    (headers, body)
}

fn parse(to: &str, raw: &str) -> Mail {
    let (headers, body) = split_headers(raw);
    let boundary = headers["content-type"]
        .split("boundary=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("multipart message");
    let (mut text, mut html) = (String::new(), String::new());
    for part in body.split(&format!("--{boundary}")).skip(1) {
        let (headers, body) = split_headers(part.trim_start_matches('\n'));
        let Some(kind) = headers.get("content-type") else {
            continue;
        };
        let body = decode(headers.get("content-transfer-encoding"), body);
        if kind.starts_with("text/html") {
            html = body;
        } else {
            text = body;
        }
    }
    Mail {
        to: to.to_string(),
        headers,
        text,
        html,
    }
}

fn decode(encoding: Option<&String>, body: &str) -> String {
    let bytes = match encoding.map(String::as_str) {
        Some("base64") => STANDARD.decode(body.replace('\n', "")).unwrap(),
        Some("quoted-printable") => {
            let body = body.replace("=\n", "");
            let mut bytes = Vec::new();
            let mut rest = body.as_bytes();
            while let [first, after @ ..] = rest {
                if *first == b'=' {
                    let hex = std::str::from_utf8(&after[..2]).unwrap();
                    bytes.push(u8::from_str_radix(hex, 16).unwrap());
                    rest = &after[2..];
                } else {
                    bytes.push(*first);
                    rest = after;
                }
            }
            bytes
        }
        _ => body.as_bytes().to_vec(),
    };
    String::from_utf8(bytes).unwrap()
}

// ---------------------------------------------------------------------------
// Site
// ---------------------------------------------------------------------------

pub struct Site {
    pub db: TestDatabase,
    pub sql: tokio_postgres::Client,
    pub url: String,
    pub http: reqwest::Client,
}

impl Site {
    /// The web site, and behind it the gateway, both on real ports.
    pub async fn open() -> Self {
        let db = TestDatabase::create().await;
        let sql = db.client().await;
        let database = db.database();
        let gateway = with_client_address(
            build_router_with_dependencies(
                "mail-test",
                Some(database.clone()),
                AccountRepository::from_environment(Some(database)),
            ),
            TrustedProxies::parse("127.0.0.1").unwrap(),
        );
        std::env::set_var("API_GATEWAY_URL", serve(gateway));
        let url = serve(app_web_frontend::build_router());
        let url = url.replace("127.0.0.1", "localhost");
        std::env::set_var("PUBLIC_SITE_URL", &url);
        Self {
            db,
            sql,
            url,
            http: reqwest::Client::new(),
        }
    }

    /// As a script of our pages does it.
    pub async fn call(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Value,
    ) -> (u16, Value) {
        let mut request = self
            .http
            .request(
                method.parse().unwrap(),
                format!("{}/game-api{path}", self.url),
            )
            .header("origin", &self.url)
            .json(&body);
        if let Some(token) = token {
            request = request.header("cookie", format!("universus_token={token}"));
        }
        let answer = request.send().await.unwrap();
        let status = answer.status().as_u16();
        (status, answer.json().await.unwrap_or_default())
    }

    pub async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        self.call("POST", path, None, body).await
    }

    /// The access token of the cookie that signing in sets, or the status.
    pub async fn login(&self, email: &str, password: &str) -> Result<String, u16> {
        let answer = self
            .http
            .post(format!("{}/game-api/api/auth/login", self.url))
            .header("origin", &self.url)
            .json(&json!({"email": email, "password": password}))
            .send()
            .await
            .unwrap();
        if !answer.status().is_success() {
            return Err(answer.status().as_u16());
        }
        let cookie = answer
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|value| value.to_str().ok()?.strip_prefix("universus_token="))
            .find_map(|rest| rest.split(';').next())
            .expect("session cookie")
            .to_string();
        Ok(cookie)
    }

    /// The limits on requests have tests of their own.
    pub async fn forget_attempts(&self) {
        self.sql
            .execute("DELETE FROM auth_login_throttles", &[])
            .await
            .unwrap();
    }

    pub async fn register(&self, name: &str) -> i32 {
        self.forget_attempts().await;
        let email = format!("{}@example.test", name.to_lowercase());
        let (status, body) = self
            .post(
                "/api/auth/register",
                json!({"username": name, "email": email, "password": PASSWORD}),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        self.sql
            .query_one("SELECT id FROM users WHERE username = $1", &[&name])
            .await
            .unwrap()
            .get(0)
    }

    /// Opens a link as a browser does, which keeps the part after `#`, and
    /// returns that part's token.
    pub async fn open_link(&self, link: &str, page: &str) -> String {
        let (address, token) = link.split_once("#token=").expect("token after #");
        assert_eq!(address, format!("{}/{page}", self.url));
        let answer = self.http.get(link).send().await.unwrap();
        assert_eq!(answer.status(), 200);
        assert!(!answer.text().await.unwrap().contains(token));
        token.to_string()
    }

    pub async fn count(&self, query: &str) -> i64 {
        self.sql.query_one(query, &[]).await.unwrap().get(0)
    }

    /// Every text and byte value of every table.
    pub async fn dump(&self) -> String {
        let tables = self
            .sql
            .query(
                "SELECT quote_ident(tablename) FROM pg_tables WHERE schemaname = 'public'",
                &[],
            )
            .await
            .unwrap();
        let mut dump = String::new();
        for table in tables {
            let table: String = table.get(0);
            let rows = self
                .sql
                .query(&format!("SELECT entry::TEXT FROM {table} AS entry"), &[])
                .await
                .unwrap();
            for row in rows {
                dump.push_str(&row.get::<_, Option<String>>(0).unwrap_or_default());
                dump.push('\n');
            }
        }
        dump
    }
}

fn serve(app: axum::Router) -> String {
    let server = axum::Server::bind(&SocketAddr::from(([127, 0, 0, 1], 0)))
        .serve(app.into_make_service_with_connect_info::<SocketAddr>());
    let address = server.local_addr();
    tokio::spawn(server);
    format!("http://{address}")
}
