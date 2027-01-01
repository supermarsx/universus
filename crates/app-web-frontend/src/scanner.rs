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
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

const SIGNALS: [&str; 7] = [
    "path",
    "agent",
    "anonymous",
    "denied",
    "blocks",
    "unusual",
    "geo",
];

fn country_mode() -> bool {
    std::env::var("UNIVERSUS_TRUST_COUNTRY_PROXY").as_deref() == Ok("true")
}

// Decode only the path and only for screening. Leave the router's URI intact.
// Ordinary paths stay borrowed. Bound work before decoding untrusted input.
fn screen_path(raw: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    if raw.len() > 2048 {
        return Cow::Borrowed(raw);
    }
    let decoded = percent_encoding::percent_decode_str(raw).decode_utf8_lossy();
    if decoded.contains('%') && decoded != raw {
        return Cow::Owned(
            percent_encoding::percent_decode_str(&decoded)
                .decode_utf8_lossy()
                .into_owned(),
        );
    }
    decoded
}

fn unusual(req: &Request<Body>, path: &str) -> bool {
    let raw = req.uri().path();
    !matches!(
        req.method().as_str(),
        "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS"
    ) || raw.len() > 2048
        || path
            .bytes()
            .any(|b| b.is_ascii_control() || matches!(b, b'\\' | b'<' | b'>'))
        || (raw.contains('%')
            && (path.contains('%') || raw.matches('/').count() != path.matches('/').count()))
        || path.split('/').any(|p| matches!(p, "." | ".."))
        || req
            .uri()
            .query()
            .is_some_and(|q| q.len() > 8192 || q.split('&').take(129).count() > 128)
}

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
    files: bool,
    auth_bots: bool,
    agents: bool,
    anonymous: bool,
    unusual: bool,
    allow: Vec<String>,
    deny: Vec<String>,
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
        let list = |key| {
            get(key)
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|s| s.len() == 2)
                .map(str::to_ascii_uppercase)
                .collect()
        };
        Self {
            unusual: get("unusual") != Some("false"),
            allow: list("geo_allow"),
            deny: list("geo_deny"),
            enabled: get("enabled") != Some("false"),
            observe: get("observe") == Some("true"),
            files: get("files") != Some("false"),
            auth_bots: get("auth_bots") == Some("true"),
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

    fn excluded(&self, country: &str) -> bool {
        self.deny.iter().any(|s| s == country)
            || (!self.allow.is_empty() && !self.allow.iter().any(|s| s == country))
    }
    fn reason(&self, path: &str, agent: &str, auth_post: bool) -> Option<&'static str> {
        let path = std::borrow::Cow::<'_, str>::from(path);
        let path = if path.bytes().any(|b| b.is_ascii_uppercase()) {
            std::borrow::Cow::Owned(path.to_ascii_lowercase())
        } else {
            path
        };
        if self.files
            && path.split('/').any(|s| {
                matches!(
                    s,
                    ".git"
                        | ".svn"
                        | ".hg"
                        | ".aws"
                        | ".ssh"
                        | ".env"
                        | "id_rsa"
                        | "id_ed25519"
                        | "wp-config.php"
                        | "phpinfo.php"
                        | "server-status"
                        | "server-info"
                        | "web.config"
                ) || s.starts_with(".env.")
            })
        {
            return Some("path");
        }
        if self.paths {
            // The URI path excludes query strings. Match whole segments, never a player's name in a query.
            if path.split('/').filter(|s| !s.is_empty()).take(1).any(|s| {
                matches!(
                    s,
                    "admin"
                        | "wp-login"
                        | "adminer.php"
                        | "php-my-admin"
                        | "adminpanel"
                        | "cpanel"
                        | "sadmin"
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
            && matches!(path.as_ref(), "/register" | "/game-api/api/auth/register")
        {
            return Some("anonymous");
        }
        if self.agents || (self.auth_bots && auth_post) {
            let lower = agent.to_ascii_lowercase();
            if self.auth_bots
                && auth_post
                && [
                    "headlesschrome/",
                    "python-requests/",
                    "python-httpx/",
                    "go-http-client/",
                    "scrapy/",
                    "phantomjs/",
                ]
                .iter()
                .any(|needle| lower.contains(needle))
            {
                return Some("agent");
            }
            if !self.agents {
                return None;
            }
            if [
                "sqlmap",
                "nikto/",
                "nuclei/",
                "wpscan",
                "masscan",
                "acunetix",
                "sadminscan",
                "zgrab/",
                "gobuster/",
                "feroxbuster/",
                "dirbuster",
                "nmap scripting engine",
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
    fn inspect(
        &mut self,
        now: Instant,
        client: Option<IpAddr>,
        path: &str,
        agent: &str,
        auth_post: bool,
        malformed: bool,
    ) -> bool {
        if !self.rules.enabled {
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
        let reason = if malformed && self.rules.unusual {
            Some("unusual")
        } else {
            self.rules.reason(path, agent, auth_post)
        };
        let Some(reason) = reason else {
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
    window: RwLock<Window>,
    countries: bool,
}
impl Guard {
    pub fn new(state: Arc<AppState>) -> Arc<Self> {
        for label in SIGNALS {
            EVENTS.add(&[label], 0);
        }
        let guard = Arc::new(Self {
            countries: country_mode(),
            state,
            window: RwLock::new(Window {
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
                            format!(
                                "{},{}",
                                SIGNALS
                                    .map(|kind| EVENTS.value(&[kind]).to_string())
                                    .join(","),
                                u8::from(country_mode())
                            ),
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
                                    guard.window.write().unwrap_or_else(|e| e.into_inner());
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

fn health_route(path: &str) -> bool {
    matches!(
        path,
        "/health" | "/ready" | "/status" | "/game-api/api/status"
    )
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
    let path = req.uri().path();
    if health_route(path) {
        return next.run(req).await;
    }
    let country = if guard.countries {
        let trusted = if let Some(peer) = peer {
            guard.state.trusted_proxies.trusts(peer.0.ip()).await
        } else {
            false
        };
        let raw = trusted
            .then(|| req.headers().get("x-universus-country"))
            .flatten()
            .and_then(|v| v.to_str().ok())
            .filter(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_alphabetic()));
        Some(raw.unwrap_or("XX").to_ascii_uppercase())
    } else {
        None
    };
    let path = screen_path(path);
    let suspicious = unusual(&req, &path);
    let auth_post = req.method() == "POST"
        && matches!(
            path.trim_end_matches('/'),
            "/game-api/api/auth/login" | "/game-api/api/auth/register"
        );
    // Normal traffic only needs a shared read. Recheck any match under
    // exclusive access before updating counters or starting a quarantine.
    let clear = {
        let window = guard.window.read().unwrap_or_else(|e| e.into_inner());
        let rules = &window.rules;
        !rules.enabled
            || (!address.is_some_and(|ip| {
                window
                    .clients
                    .get(&ip)
                    .is_some_and(|entry| entry.blocked && entry.until > Instant::now())
            }) && !(suspicious && rules.unusual)
                && !country.as_ref().is_some_and(|code| rules.excluded(code))
                && rules.reason(&path, agent, auth_post).is_none())
    };
    if !clear {
        let mut window = guard.window.write().unwrap_or_else(|e| e.into_inner());
        if window.rules.enabled {
            if country
                .as_ref()
                .is_some_and(|code| window.rules.excluded(code))
            {
                EVENTS.add(&["geo"], 1);
                if !window.rules.observe {
                    EVENTS.add(&["denied"], 1);
                    return (StatusCode::FORBIDDEN, [("cache-control", "no-store")])
                        .into_response();
                }
            }
        }
        let now = Instant::now();
        if window.inspect(now, address, &path, agent, auth_post, suspicious) {
            if suspicious && window.rules.unusual {
                return (StatusCode::BAD_REQUEST, [("cache-control", "no-store")]).into_response();
            }
            let wait = address
                .and_then(|ip| window.clients.get(&ip))
                .filter(|entry| entry.blocked)
                .map_or(1, |entry| {
                    entry.until.saturating_duration_since(now).as_secs() + 1
                });
            return (
                StatusCode::TOO_MANY_REQUESTS,
                [
                    ("cache-control", "no-store".to_string()),
                    ("retry-after", wait.to_string()),
                ],
            )
                .into_response();
        }
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn geo_deny_wins_and_safe_routes_stay_open() {
        let rules = Rules::read(
            &serde_json::json!({"security.scanner_geo_allow":"PT, de","security.scanner_geo_deny":"DE"}),
        );
        assert!(rules.excluded("DE") && rules.excluded("XX") && !rules.excluded("PT"));
        assert_eq!(rules.reason("/admin/", "Browser", false), Some("path"));
        assert_eq!(rules.reason("/player/42", "Browser", false), None);
        let request = |path: &str| Request::builder().uri(path).body(Body::empty()).unwrap();
        assert!(!unusual(&request("/galaxy/1/2/3"), "/galaxy/1/2/3"));
        assert!(unusual(&request("/bad/%00"), &screen_path("/bad/%00")));
    }
    #[test]
    fn path_checks_ignore_query_and_distinguish_files_from_similar_names() {
        let rules = Rules::read(&serde_json::Value::Null);
        for raw in [
            "/private/%2eENV.local",
            "/backup/.git/config",
            "/%2561dmin",
            "/debug/phpinfo.php",
        ] {
            assert_eq!(rules.reason(&screen_path(raw), "", false), Some("path"));
        }
        let req = Request::get("/player/administrator42?name=.env")
            .body(Body::empty())
            .unwrap();
        assert_eq!(rules.reason(req.uri().path(), "", false), None);
        let off = Rules::read(&serde_json::json!({"security.scanner_files":"false"}));
        assert_eq!(off.reason("/backup/.git/config", "", false), None);
        for raw in [
            "/foo/%252e./other",
            "/foo/%2500",
            "/foo/%2Ftest",
            "/foo/%5Ctest",
        ] {
            let req = Request::get(raw).body(Body::empty()).unwrap();
            assert!(unusual(&req, &screen_path(raw)));
        }
    }

    #[test]
    fn sign_in_bot_screening_is_independent_and_opt_in() {
        let path = "/game-api/api/auth/login";
        let agent = "HeadlessChrome/124";
        assert_eq!(
            Rules::read(&serde_json::Value::Null).reason(path, agent, true),
            None
        );
        let rules = Rules::read(
            &serde_json::json!({"security.scanner_auth_bots":"true","security.scanner_agents":"false"}),
        );
        assert_eq!(rules.reason(path, agent, true), Some("agent"));
        assert_eq!(rules.reason(path, agent, false), None);
        assert_eq!(rules.reason(path, "Mozilla/5.0", true), None);
    }

    #[test]
    fn malformed_requests_share_the_threshold_but_monitor_never_blocks() {
        let now = Instant::now();
        let ip = Some("192.0.2.1".parse().unwrap());
        let mut w = Window {
            rules: Rules::read(&serde_json::json!({"security.scanner_observe":"true"})),
            clients: HashMap::new(),
            cleanup: now,
        };
        for _ in 0..5 {
            assert!(!w.inspect(now, ip, "/bad", "", false, true));
        }
        assert!(w.clients.is_empty());
        w.rules.observe = false;
        for _ in 0..2 {
            assert!(w.inspect(now, ip, "/bad", "", false, true));
        }
        assert!(!w.inspect(now, ip, "/login", "", false, false));
        assert!(w.inspect(now, ip, "/admin", "", false, false));
        assert!(w.inspect(now, ip, "/login", "", false, false));
    }

    #[test]
    fn only_repeated_signals_quarantine_and_expire_without_extension() {
        let now = Instant::now();
        let ip = Some("192.0.2.1".parse().unwrap());
        let mut w = Window {
            rules: Rules::read(&serde_json::Value::Null),
            clients: HashMap::new(),
            cleanup: now,
        };
        assert!(!w.inspect(now, ip, "/login", "Mozilla/5.0", false, false));
        assert!(w.inspect(now, ip, "/sadmin/", "", false, false));
        assert!(w.inspect(now, ip, "/", "Nikto/2", false, false));
        assert!(!w.inspect(now, ip, "/", "", false, false));
        assert!(w.inspect(now, ip, "/.env", "", false, false));
        assert!(health_route("/health"));
        assert!(!health_route("/%68ealth"));
        assert!(w.inspect(
            now + Duration::from_secs(599),
            ip,
            "/login",
            "",
            false,
            false
        ));
        assert!(!w.inspect(
            now + Duration::from_secs(600),
            ip,
            "/login",
            "",
            false,
            false
        ));
        w.rules.observe = true;
        assert!(!w.inspect(
            now + Duration::from_secs(601),
            ip,
            "/sadmin",
            "",
            false,
            false
        ));
    }
}
