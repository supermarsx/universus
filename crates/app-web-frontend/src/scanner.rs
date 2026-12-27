//! Public web traffic only. Never log client addresses or raw request strings.
use crate::AppState;
use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use platform_observability::metrics::Counter;
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const SIGNALS: [&str; 5] = ["path", "agent", "anonymous", "denied", "blocks"];
static EVENTS: Counter = Counter::new(
    "universus_scanner_events_total",
    "player_request_screening_total",
    &["kind"],
);

#[derive(Debug, PartialEq)]
struct Rules {
    enabled: bool,
    observe: bool,
    paths: bool,
    agents: bool,
    anonymous: bool,
    extra: Vec<String>,
    threshold: u64,
    window: Duration,
    hold: Duration,
}

impl Rules {
    fn read(value: &serde_json::Value) -> Self {
        let get = |key: &str| {
            value
                .get(format!("security.scanner_{key}"))
                .and_then(|v| v.as_str())
        };
        let num = |key, initial: u64, max| {
            get(key)
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(initial)
                .clamp(1, max)
        };
        Self {
            enabled: get("enabled") != Some("false"),
            observe: get("observe") == Some("true"),
            paths: get("paths") != Some("false"),
            agents: get("agents") != Some("false"),
            anonymous: get("anonymous") == Some("true"),
            extra: get("extra")
                .unwrap_or("")
                .split(',')
                .map(str::trim)
                .filter(|m| (5..=64).contains(&m.len()))
                .take(32)
                .map(str::to_ascii_lowercase)
                .collect(),
            threshold: num("threshold", 3, 100),
            window: Duration::from_secs(num("window", 90, 3600)),
            hold: Duration::from_secs(num("hold", 600, 86400)),
        }
    }

    fn reason(&self, path: &str, agent: &str) -> Option<&'static str> {
        if self.paths {
            let path = path.to_ascii_lowercase();
            // The URI path excludes query strings. Match whole segments, never a player's name in a query.
            if path.split('/').filter(|s| !s.is_empty()).take(1).any(|s| {
                matches!(
                    s,
                    "sadmin"
                        | "sadminscan"
                        | "wp-admin"
                        | "wp-login.php"
                        | "phpmyadmin"
                        | "admin.php"
                        | ".env"
                        | ".git"
                        | "xmlrpc.php"
                        | "administrator"
                )
            }) {
                return Some("path");
            }
        }
        if self.anonymous
            && agent.is_empty()
            && matches!(path, "/register" | "/game-api/api/auth/register")
        {
            return Some("anonymous");
        }
        if self.agents {
            let lower = agent.to_ascii_lowercase();
            if [
                "sqlmap",
                "nikto/",
                "nuclei/",
                "wpscan",
                "masscan",
                "acunetix",
                "sadminscan",
                "zgrab/",
            ]
            .iter()
            .any(|needle| lower.contains(needle))
                || self.extra.iter().any(|needle| lower.contains(needle))
            {
                return Some("agent");
            }
        }
        None
    }
}

struct Entry {
    hits: u64,
    until: Instant,
    blocked: bool,
}
struct Window {
    rules: Rules,
    clients: HashMap<IpAddr, Entry>,
    cleanup: Instant,
}
impl Window {
    fn inspect(&mut self, now: Instant, client: Option<IpAddr>, path: &str, agent: &str) -> bool {
        if !self.rules.enabled
            || matches!(
                path,
                "/health" | "/ready" | "/status" | "/game-api/api/status"
            )
        {
            return false;
        }
        if self.cleanup <= now {
            self.clients.retain(|_, e| e.until > now);
            self.cleanup = now + Duration::from_secs(30);
        }
        if client
            .and_then(|ip| self.clients.get(&ip))
            .is_some_and(|e| e.blocked && e.until > now)
        {
            EVENTS.add(&["denied"], 1);
            return true;
        }
        let Some(reason) = self.rules.reason(path, agent) else {
            return false;
        };
        EVENTS.add(&[reason], 1);
        if self.rules.observe {
            return false;
        }
        if let Some(ip) =
            client.filter(|ip| self.clients.len() < 16384 || self.clients.contains_key(ip))
        {
            let entry = self.clients.entry(ip).or_insert(Entry {
                hits: 0,
                until: now + self.rules.window,
                blocked: false,
            });
            if entry.until <= now {
                *entry = Entry {
                    hits: 0,
                    until: now + self.rules.window,
                    blocked: false,
                };
            }
            entry.hits += 1;
            if entry.hits >= self.rules.threshold {
                entry.blocked = true;
                entry.until = now + self.rules.hold;
                EVENTS.add(&["blocks"], 1);
            }
        }
        if reason == "anonymous" {
            return false;
        }
        EVENTS.add(&["denied"], 1);
        true
    }
}

pub(super) struct Guard {
    state: Arc<AppState>,
    window: Mutex<Window>,
}
impl Guard {
    pub fn new(state: Arc<AppState>) -> Arc<Self> {
        for label in SIGNALS {
            EVENTS.add(&[label], 0);
        }
        let guard = Arc::new(Self {
            state,
            window: Mutex::new(Window {
                rules: Rules::read(&serde_json::Value::Null),
                clients: HashMap::new(),
                cleanup: Instant::now(),
            }),
        });
        if let Ok(host) = std::env::var("ADMIN_API_URL") {
            let weak = Arc::downgrade(&guard);
            tokio::spawn(async move {
                let url = format!("{}/api/admin/site-address", host.trim_end_matches('/'));
                let Ok(client) = reqwest::Client::builder()
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(3))
                    .build()
                else {
                    return;
                };
                while weak.strong_count() > 0 {
                    if let Ok(reply) = client
                        .get(&url)
                        .header("x-scanner-policy", "1")
                        .header(
                            "x-scanner-counts",
                            SIGNALS
                                .map(|kind| EVENTS.value(&[kind]).to_string())
                                .join(","),
                        )
                        .send()
                        .await
                    {
                        if let Ok(body) = reply.json::<serde_json::Value>().await {
                            if let Some(data) = body
                                .get("data")
                                .filter(|d| d.get("security.scanner_enabled").is_some())
                            {
                                let Some(guard) = weak.upgrade() else {
                                    return;
                                };
                                let mut window =
                                    guard.window.lock().unwrap_or_else(|e| e.into_inner());
                                let rules = Rules::read(data);
                                if rules != window.rules {
                                    window.rules = rules;
                                    window.clients.clear();
                                }
                            }
                        }
                    }
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
            });
        }
        guard
    }
}

pub(super) async fn check(guard: Arc<Guard>, req: Request<Body>, next: Next<Body>) -> Response {
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().copied();
    let client = crate::session::client_address(&guard.state, peer.as_ref(), req.headers()).await;
    // Do not quarantine a reverse proxy or shared private gateway.
    let address = client.filter(|ip| match ip {
        IpAddr::V4(v) => !v.is_private() && !v.is_loopback() && !v.is_link_local(),
        IpAddr::V6(v) => !v.is_unique_local() && !v.is_loopback() && !v.is_unicast_link_local(),
    });
    let agent = req
        .headers()
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let denied = guard
        .window
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .inspect(Instant::now(), address, req.uri().path(), agent);
    if denied {
        return (StatusCode::NOT_FOUND, [("cache-control", "no-store")]).into_response();
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_repeated_signals_quarantine_and_expire_without_extension() {
        let now = Instant::now();
        let ip = Some("192.0.2.1".parse().unwrap());
        let mut w = Window {
            rules: Rules::read(&serde_json::Value::Null),
            clients: HashMap::new(),
            cleanup: now,
        };
        assert!(!w.inspect(now, ip, "/login", "Mozilla/5.0"));
        assert!(w.inspect(now, ip, "/sadmin/", ""));
        assert!(w.inspect(now, ip, "/", "Nikto/2"));
        assert!(!w.inspect(now, ip, "/", ""));
        assert!(w.inspect(now, ip, "/.env", ""));
        assert!(!w.inspect(now, ip, "/health", ""));
        assert!(w.inspect(now + Duration::from_secs(599), ip, "/login", ""));
        assert!(!w.inspect(now + Duration::from_secs(600), ip, "/login", ""));
        w.rules.observe = true;
        assert!(!w.inspect(now + Duration::from_secs(601), ip, "/sadmin", ""));
    }
}
