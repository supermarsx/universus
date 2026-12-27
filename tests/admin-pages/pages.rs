//! ACT, RBA, MOD, ANT, GDP: the pages for people and safety, against the real
//! services. The browser part is `browser.mjs`, which asks this program for
//! what a page cannot do: codes, the database, and what players do.

// This file uses a part of it.
#[allow(dead_code)]
#[path = "../admin-security/stack.rs"]
mod stack;

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU8, Ordering};

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use stack::{email, json_of, Site, Stack, Staff, PASSWORD};
use tokio_postgres::SimpleQueryMessage;

/// The default roles and what they hold of the permissions these pages need.
const ROLES: &[(&str, &[&str])] = &[
    ("superadmin", &["*"]),
    (
        "super_game_master",
        &[
            "analytics:view",
            "user:read",
            "game:events",
            "game:resources",
            "fleet:manage",
            "monitoring:read",
            "reports:read",
        ],
    ),
    (
        "game_master",
        &[
            "analytics:view",
            "user:read",
            "game:events",
            "game:resources",
            "fleet:manage",
            "monitoring:read",
            "reports:read",
        ],
    ),
    (
        "super_mod",
        &[
            "analytics:view",
            "user:read",
            "content:moderate",
            "reports:read",
            "monitoring:read",
        ],
    ),
    (
        "mod",
        &[
            "user:read",
            "content:moderate",
            "reports:read",
            "monitoring:read",
        ],
    ),
    (
        "auditor",
        &["monitoring:read", "audit:read", "analytics:view"],
    ),
    ("support", &["user:read", "reports:read", "analytics:view"]),
    ("finance", &["user:read"]),
    ("privacy_officer", &["privacy:read"]),
    ("ads_manager", &[]),
];

/// A page, what it needs, and the call it begins with.
const PAGES: &[(&str, &[&str], &str)] = &[
    ("/players", &["user:read"], "users"),
    ("/reports", &["reports:read"], "cases"),
    ("/anticheat", &["reports:read"], "anticheat/cases"),
    ("/appeals", &["reports:read"], "anticheat/appeals"),
    ("/chat-log", &["content:moderate"], "chat?universeId=1"),
    ("/privacy", &["privacy:read"], "privacy/requests"),
    ("/audit", &["audit:read"], "audit"),
    ("/repairs", &["fleet:manage"], "fleets/stuck"),
    ("/repairs", &["game:resources"], "orders/failed"),
    ("/achievements", &["game:events"], "achievements"),
    ("/seasons", &["game:events"], "seasons/1"),
    ("/score-checks", &["monitoring:read"], "score-checks/1"),
    ("/monitoring", &["monitoring:read"], "monitoring"),
    ("/incidents", &["monitoring:read"], "status"),
    ("/statistics", &["analytics:view"], "analytics"),
];

#[tokio::test(flavor = "multi_thread")]
async fn each_default_role_sees_its_pages_and_the_api_refuses_the_rest() {
    let stack = Stack::start().await;
    let ada = stack.register("Ada").await;
    for (index, (role, held)) in ROLES.iter().enumerate() {
        // Role names are reserved during player registration.
        let name = format!("Lyra{index:02}");
        let mut staff = stack.staff_member(&stack.own, &name, role).await;
        for site in stack.sites() {
            staff.browser.site = site.clone();
            let (_, home) = staff.browser.page(&stack, "").await;
            for (path, needed, call) in PAGES {
                let holds = |needed: &str| held.contains(&"*") || held.contains(&needed);
                let link = format!("href=\"/{}{path}\"", staff.browser.slug);
                let is_open = PAGES
                    .iter()
                    .filter(|page| page.0 == *path)
                    .any(|page| page.1.iter().any(|needed| holds(needed)));
                let (status, page) = staff.browser.page(&stack, path).await;
                let context = format!("{} {role} {path}", site.mode);
                assert_eq!(home.contains(&link), is_open, "{context}");
                assert_eq!(status == StatusCode::OK, is_open, "{context}: {status}");
                assert_eq!(page.contains("data-view"), is_open, "{context}");
                let call = format!("/api/admin/{call}");
                let (status, answer) = staff
                    .browser
                    .call(&stack, Method::GET, &call, Value::Null)
                    .await;
                let allowed = needed.iter().any(|needed| holds(needed));
                let expected = if allowed {
                    StatusCode::OK
                } else {
                    StatusCode::FORBIDDEN
                };
                assert_eq!(status, expected, "{context} {call}: {answer}");
            }
            // What waits is for everybody, with nothing they may not see.
            let (status, waiting) = staff
                .browser
                .call(&stack, Method::GET, "/api/admin/waiting", Value::Null)
                .await;
            assert_eq!(status, StatusCode::OK, "{role}: {waiting}");
            assert_eq!(waiting["data"]["userId"], staff.id);
            for (field, needed) in [
                ("cases", "reports:read"),
                ("appeals", "reports:read"),
                ("privacyRequests", "privacy:read"),
                ("fleetsStuck", "fleet:manage"),
                ("refundsOwed", "game:resources"),
                ("ordersDelayed", "game:resources"),
                ("deadMessages", "monitoring:read"),
            ] {
                let shown = held.contains(&"*") || held.contains(&needed);
                assert_eq!(waiting["data"][field].is_i64(), shown, "{role}: {field}");
            }
        }
        if held.is_empty() {
            for (path, body) in [
                ("block", json!({"endsAtUnix": null})),
                ("warn", json!({})),
                ("mute", json!({"endsAtUnix": null})),
                ("view", json!({})),
            ] {
                let mut body = body;
                body["commandId"] = json!(format!("without-right-{path}"));
                body["reason"] = json!("without a right");
                let path = format!("/api/admin/users/{ada}/{path}");
                let (status, answer) = staff.browser.post(&stack, &path, body).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {answer}");
            }
        }
    }
    let banned: bool = stack
        .sql
        .query_one("SELECT is_banned FROM users WHERE id = $1", &[&ada])
        .await
        .unwrap()
        .get(0);
    assert!(!banned);
}

/// The people of one browser run.
struct Cast {
    stack: Stack,
    site: Site,
    staff: HashMap<String, Staff>,
    players: HashMap<String, String>,
}

impl Cast {
    /// A request of a player to the gateway.
    async fn play(&self, who: &str, request: &str, body: &Value) -> (StatusCode, Value, String) {
        // Few requests may come from one address.
        static ADDRESS: AtomicU8 = AtomicU8::new(1);
        let (method, path) = request.split_once(' ').unwrap();
        let mut call = self
            .stack
            .http
            .request(
                method.parse().unwrap(),
                format!("{}{path}", self.stack.gateway),
            )
            .header(
                "x-forwarded-for",
                format!("198.51.100.{}", ADDRESS.fetch_add(1, Ordering::Relaxed)),
            );
        if let Some(token) = self.players.get(who) {
            call = call.header("authorization", format!("Bearer {token}"));
        }
        if !body.is_null() {
            call = call
                .header("content-type", "application/json")
                .body(body.to_string());
        }
        let answer = call.send().await.unwrap();
        let status = answer.status();
        let token = answer
            .headers()
            .get(platform_auth::ACCESS_TOKEN_HEADER)
            .map(|token| token.to_str().unwrap().to_string())
            .unwrap_or_default();
        (status, json_of(answer).await, token)
    }

    async fn sign_in(&self, name: &str) -> (StatusCode, Value, String) {
        let body = json!({"email": email(name), "password": PASSWORD});
        self.play("", "POST /api/auth/login", &body).await
    }

    /// The first column of what a statement returns, one row in a line.
    async fn sql(&self, statement: &str) -> Result<String, String> {
        let rows = self
            .stack
            .sql
            .simple_query(statement)
            .await
            .map_err(|error| format!("{error:?}"))?;
        Ok(rows
            .iter()
            .filter_map(|row| match row {
                SimpleQueryMessage::Row(row) => Some(row.get(0).unwrap_or("").to_string()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"))
    }

    /// Answers one question of `browser.mjs`.
    async fn answer(&mut self, question: &Value) -> Result<Value, String> {
        let text = |name: &str| question[name].as_str().unwrap_or_default().to_string();
        match text("ask").as_str() {
            "sql" => self.sql(&text("text")).await.map(Value::String),
            "code" => {
                let who = self.staff.get(&text("who")).ok_or("nobody")?;
                Ok(json!(self.stack.fresh_code(&who.secret).await))
            }
            "player" => {
                let name = text("who");
                let id = self.stack.register(&name).await;
                platform_testkit::verify_address(&self.stack.sql, id).await;
                let (status, answer, token) = self.sign_in(&name).await;
                if status != StatusCode::OK || token.is_empty() {
                    return Err(format!("{status} {answer}"));
                }
                self.players.insert(name, token);
                Ok(json!(id))
            }
            "role" => {
                let query = format!("SELECT id FROM users WHERE username = '{}'", text("who"));
                let id = self.sql(&query).await?.parse().map_err(|_| "nobody")?;
                self.stack.db.grant_staff_role(id, &text("text")).await;
                Ok(Value::Null)
            }
            // Somebody who joins the staff later, signed in.
            "staff" => {
                let (name, role) = (text("who"), text("text"));
                let person = self.stack.staff_member(&self.site, &name, &role).await;
                let known = json!({"id": person.id, "cookies": person.browser.cookies});
                self.staff.insert(name, person);
                Ok(known)
            }
            "sign-in" => {
                let (status, answer, _) = self.sign_in(&text("who")).await;
                Ok(json!({"status": status.as_u16(), "answer": answer}))
            }
            "play" => {
                let request = text("text");
                let (status, answer, _) =
                    self.play(&text("who"), &request, &question["body"]).await;
                Ok(json!({"status": status.as_u16(), "answer": answer}))
            }
            other => Err(format!("unknown question {other}")),
        }
    }
}

async fn in_a_browser(site_of: fn(&Stack) -> &Site) {
    let stack = Stack::start().await;
    let site = site_of(&stack).clone();
    let mut staff = HashMap::new();
    for (name, role) in [
        ("Gamma", "game_master"),
        ("Gustav", "game_master"),
        ("Molly", "mod"),
        ("Sven", "super_mod"),
        ("Petra", "privacy_officer"),
        ("Paul", "privacy_officer"),
        ("Audrey", "auditor"),
        ("Selma", "support"),
        ("Adele", "ads_manager"),
        ("Fiona", "finance"),
        ("Boss", "superadmin"),
    ] {
        staff.insert(
            name.to_string(),
            stack.staff_member(&site, name, role).await,
        );
    }
    let people: Value = staff
        .iter()
        .map(|(name, person)| {
            (
                name.clone(),
                json!({"id": person.id, "cookies": person.browser.cookies}),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into();
    let slug = stack.slug();
    let setup = json!({
        "mode": site.mode,
        "base": format!("{}/{slug}", site.origin()),
        "game": stack.shared.origin(),
        "password": PASSWORD,
        "people": people,
    });
    let mut cast = Cast {
        stack,
        site,
        staff,
        players: HashMap::new(),
    };
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/admin-pages/browser.mjs");
    let mut browser = std::process::Command::new("node")
        .arg(script)
        .env("SETUP", setup.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("this test needs Node.js");
    let mut input = browser.stdin.take().unwrap();
    let (send, mut lines) = tokio::sync::mpsc::unbounded_channel();
    let output = browser.stdout.take().unwrap();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(output)
            .lines()
            .map_while(Result::ok)
        {
            let _ = send.send(line);
        }
    });
    while let Some(line) = lines.recv().await {
        let Some(question) = line.strip_prefix("ASK ") else {
            println!("{line}");
            continue;
        };
        let question: Value = serde_json::from_str(question).unwrap();
        let answer = match cast.answer(&question).await {
            Ok(value) => json!({"value": value}),
            Err(error) => json!({"error": error}),
        };
        use std::io::Write;
        if writeln!(input, "{answer}").is_err() {
            break;
        }
    }
    let status = browser.wait().unwrap();
    // Neither the pages nor the services wrote the address down.
    let logs = cast.stack.logs();
    assert!(!logs.contains(&slug), "the address is in a log");
    if !status.success() {
        // The pages only show the number 503. This is what lies behind it.
        for line in logs
            .lines()
            .filter(|line| ["ERROR", "WARN"].iter().any(|level| line.contains(level)))
        {
            println!("{}: {line}", cast.site.mode);
        }
    }
    assert!(
        status.success(),
        "{}: see the lines with FAIL above",
        cast.site.mode
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn staff_work_in_a_browser_on_the_own_port() {
    in_a_browser(|stack| &stack.own).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn staff_work_in_a_browser_on_the_shared_port() {
    in_a_browser(|stack| &stack.shared).await;
}
