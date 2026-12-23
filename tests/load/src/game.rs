//! What all players share: the way to the gateway, their sessions, the bank, and
//! what the game has promised them.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use adapter_provider_payments::fake::FakeStripe;
use rand::seq::SliceRandom;
use reqwest::Method;
use serde_json::{json, Value};

use crate::measure::Measurements;

pub const PASSWORD: &str = "Str0ng-Commander-Password";

pub type Place = (i32, i32, i32);

#[derive(Debug, Clone)]
pub struct Site {
    pub id: i32,
    pub place: Place,
    pub moon: Option<i32>,
}

#[derive(Debug, Clone)]
pub struct Person {
    pub id: i32,
    pub name: String,
    pub sites: Vec<Site>,
    pub alliance: Option<i32>,
    pub is_founder: bool,
}

struct Session {
    access: String,
    refresh: String,
    renew_at: Instant,
}

pub struct Answer {
    /// 0 without an answer.
    pub status: u16,
    pub body: Value,
}

impl Answer {
    pub fn is_done(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// An order that the game confirmed. It has to be there at the end.
#[derive(Debug, Clone)]
pub struct Promise {
    pub kind: &'static str,
    /// Where the answer named it, which tells what it is.
    pub what: &'static str,
    pub user_id: i32,
    pub command: String,
    pub id: i64,
}

pub struct Game {
    pub people: Vec<Person>,
    /// Those who play now: the first ones of `people`.
    pub active: usize,
    pub gateways: Vec<String>,
    pub socket: String,
    pub http: reqwest::Client,
    pub measured: Measurements,
    pub bank: FakeStripe,
    pub promises: Mutex<Vec<Promise>>,
    /// Two answers to one key that name different orders.
    pub contradictions: Mutex<Vec<String>>,
    pub stop: AtomicBool,
    pub events_received: AtomicU64,
    pub sockets_lost: AtomicU64,
    sessions: Vec<tokio::sync::Mutex<Option<Session>>>,
    commands: AtomicU64,
    answers: Mutex<HashMap<String, i64>>,
}

/// The innermost reason, which names what the system said.
fn lost(error: &reqwest::Error) -> Value {
    let mut reason: &dyn std::error::Error = error;
    while let Some(source) = reason.source() {
        reason = source;
    }
    let when = if error.is_connect() {
        "connecting"
    } else if error.is_timeout() {
        "waiting too long"
    } else {
        "under way"
    };
    json!({ "error": format!("{when}: {reason}") })
}

impl Game {
    pub fn new(
        people: Vec<Person>,
        active: usize,
        gateways: Vec<String>,
        socket: String,
        bank: FakeStripe,
    ) -> Self {
        Self {
            sessions: (0..active).map(|_| tokio::sync::Mutex::new(None)).collect(),
            active,
            people,
            gateways,
            socket,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .pool_max_idle_per_host(2_000)
                .build()
                .expect("an HTTP client"),
            measured: Measurements::default(),
            bank,
            promises: Mutex::default(),
            contradictions: Mutex::default(),
            stop: AtomicBool::new(false),
            events_received: AtomicU64::new(0),
            sockets_lost: AtomicU64::new(0),
            commands: AtomicU64::new(1),
            answers: Mutex::default(),
        }
    }

    pub fn is_over(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn new_command(&self) -> String {
        // The shop wants at least eight characters.
        format!("load-{:07}", self.commands.fetch_add(1, Ordering::Relaxed))
    }

    pub fn site_of(&self, who: usize) -> &Site {
        let sites = &self.people[who].sites;
        sites.choose(&mut rand::thread_rng()).expect("a planet")
    }

    fn address(&self, who: usize) -> String {
        format!("10.{}.{}.{}", who / 62_500, who / 250 % 250, who % 250 + 1)
    }

    async fn request(
        &self,
        who: usize,
        token: Option<&str>,
        method: &Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<reqwest::Response, reqwest::Error> {
        // Each player stays at one gateway while it answers.
        let gateway = &self.gateways[who % self.gateways.len()];
        let mut request = self
            .http
            .request(method.clone(), format!("{gateway}{path}"))
            .header("x-forwarded-for", self.address(who));
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        if let Some(body) = body {
            request = request
                .header("content-type", "application/json")
                .body(body.to_string());
        }
        request.send().await
    }

    /// A token that is good now. Signs in, or renews the session.
    pub async fn token(&self, who: usize) -> Option<String> {
        let mut session = self.sessions[who].lock().await;
        if let Some(session) = session.as_ref() {
            if session.renew_at > Instant::now() {
                return Some(session.access.clone());
            }
        }
        let renewal = session.as_ref().map(|session| {
            (
                "renew session",
                "/api/auth/refresh",
                json!({ "refreshToken": session.refresh }),
            )
        });
        let email = format!("{}@example.test", self.people[who].name.to_lowercase());
        let sign_in = (
            "sign in",
            "/api/auth/login",
            json!({ "email": email, "password": PASSWORD }),
        );
        for (kind, path, body) in renewal.into_iter().chain([sign_in]) {
            let started = Instant::now();
            let answer = match self
                .request(who, None, &Method::POST, path, Some(&body))
                .await
            {
                Ok(answer) => answer,
                Err(error) => {
                    self.measured
                        .note(kind, 0, started.elapsed(), &lost(&error));
                    return None;
                }
            };
            let status = answer.status().as_u16();
            let header = |name: &str| {
                let value = answer.headers().get(name)?.to_str().ok()?;
                Some(value.to_string())
            };
            let tokens =
                header("x-universus-access-token").zip(header("x-universus-refresh-token"));
            let text = answer.text().await.unwrap_or_default();
            let body: Value = serde_json::from_str(&text).unwrap_or_default();
            self.measured.note(kind, status, started.elapsed(), &body);
            if let Some((access, refresh)) = tokens {
                let good_for = body["data"]["expiresInSeconds"].as_u64().unwrap_or(300);
                let renew_at = Instant::now() + Duration::from_secs(good_for * 3 / 4);
                *session = Some(Session {
                    access: access.clone(),
                    refresh,
                    renew_at,
                });
                return Some(access);
            }
        }
        *session = None;
        None
    }

    pub async fn send(
        &self,
        kind: &'static str,
        who: usize,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Answer {
        let Some(token) = self.token(who).await else {
            return Answer {
                status: 0,
                body: Value::Null,
            };
        };
        let started = Instant::now();
        let mut answer = Answer {
            status: 0,
            body: Value::Null,
        };
        let mut reason = Value::Null;
        match self.request(who, Some(&token), &method, path, body).await {
            Ok(response) => {
                let status = response.status().as_u16();
                match response.text().await {
                    Ok(text) => {
                        answer = Answer {
                            status,
                            body: serde_json::from_str(&text).unwrap_or_default(),
                        };
                    }
                    Err(error) => reason = lost(&error),
                }
            }
            Err(error) => reason = lost(&error),
        }
        let noted = if answer.status == 0 {
            &reason
        } else {
            &answer.body
        };
        self.measured
            .note(kind, answer.status, started.elapsed(), noted);
        if answer.status == 401 {
            *self.sessions[who].lock().await = None;
        }
        answer
    }

    pub async fn read(&self, kind: &'static str, who: usize, path: &str) -> Answer {
        self.send(kind, who, Method::GET, path, None).await
    }

    pub async fn post(&self, kind: &'static str, who: usize, path: &str, body: Value) -> Answer {
        self.send(kind, who, Method::POST, path, Some(&body)).await
    }

    /// An order with a key. Without an answer it is sent again with the same key,
    /// as the pages do. `id` is where the answer names what was made.
    pub async fn order(
        &self,
        kind: &'static str,
        who: usize,
        path: &str,
        mut body: Value,
        command: &str,
        id: &'static str,
    ) -> Answer {
        body["commandId"] = command.into();
        let mut answer = self.post(kind, who, path, body.clone()).await;
        for _ in 0..8 {
            let is_unsure = answer.status == 0 || answer.status == 503;
            if !is_unsure || self.is_over() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(700)).await;
            answer = self.post(kind, who, path, body.clone()).await;
        }
        if answer.is_done() {
            self.promised(kind, who, command, id, &answer.body);
        }
        answer
    }

    fn promised(
        &self,
        kind: &'static str,
        who: usize,
        command: &str,
        what: &'static str,
        body: &Value,
    ) {
        let id = body
            .pointer(what)
            .and_then(|id| id.as_i64().or_else(|| id.as_str()?.parse().ok()));
        let user_id = self.people[who].id;
        let Some(id) = id else {
            self.contradictions
                .lock()
                .unwrap()
                .push(format!("{kind}: the answer to {command} names no order"));
            return;
        };
        let known = {
            let mut answers = self.answers.lock().unwrap();
            *answers.entry(format!("{user_id} {command}")).or_insert(id)
        };
        if known != id {
            self.contradictions.lock().unwrap().push(format!(
                "{kind}: {command} of player {user_id} made {known} and {id}"
            ));
        }
        self.promises.lock().unwrap().push(Promise {
            kind,
            what,
            user_id,
            command: command.to_string(),
            id,
        });
    }

    /// Different keys may never be answered with the same new order.
    pub fn one_order_for_two_keys(&self) -> Vec<String> {
        let promises = self.promises.lock().unwrap();
        let mut commands = HashMap::<(&str, &str, i64), HashSet<&str>>::new();
        for promise in promises.iter() {
            commands
                .entry((promise.kind, promise.what, promise.id))
                .or_default()
                .insert(&promise.command);
        }
        commands
            .into_iter()
            .filter(|(_, commands)| commands.len() > 1)
            .map(|((kind, _, id), commands)| format!("{kind} {id} answers {commands:?}"))
            .collect()
    }
}
