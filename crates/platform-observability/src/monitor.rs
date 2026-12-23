//! Whether a service can do its work, and the port that tells.
//!
//! With `METRICS_PORT` a service opens a second port with `/health`, `/ready` and
//! `/metrics`. That port is for Prometheus and the container only: it must never
//! be published. Without the setting there is no such port.

use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::RawQuery;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use tokio::sync::Mutex;

use crate::metrics::{render, Figure, Gauge};
use crate::work::stopped_loops;

static UP: Gauge = Gauge::new(
    "universus_dependency_up",
    "Whether something the service uses answers",
    &["dependency"],
);
static READY: Gauge = Gauge::new(
    "universus_ready",
    "Whether the service can do its work",
    &[],
);
static STARTED: Gauge = Gauge::new(
    "universus_start_timestamp_seconds",
    "When the service started",
    &[],
);

static MONITOR: OnceLock<Arc<Monitor>> = OnceLock::new();

/// A dependency that takes longer is as good as gone.
const LIMIT: Duration = Duration::from_secs(3);
/// Many may ask; the dependencies are asked once a second at most.
const KEEP: Duration = Duration::from_secs(1);
/// Longer than a load balancer needs to notice that `/health` fails.
const DRAIN: Duration = Duration::from_secs(5);

type Answer<T> = Pin<Box<dyn Future<Output = T> + Send>>;
type Ask<T> = Box<dyn Fn() -> Answer<T> + Send + Sync>;

struct Dependency {
    name: &'static str,
    /// Without it the service cannot work. Otherwise it works, but worse.
    needed: bool,
    ask: Ask<Result<(), String>>,
}

#[derive(Default)]
struct Last {
    at: Option<Instant>,
    readiness: Readiness,
}

/// What is wrong at the moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Readiness {
    /// The service cannot work.
    pub missing: Vec<String>,
    /// The service works without them, but worse.
    pub impaired: Vec<String>,
}

impl Readiness {
    pub fn is_ready(&self) -> bool {
        self.missing.is_empty()
    }
}

impl IntoResponse for Readiness {
    fn into_response(self) -> Response {
        let (code, status) = match (self.is_ready(), self.impaired.is_empty()) {
            (false, _) => (StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
            (true, false) => (StatusCode::OK, "degraded"),
            (true, true) => (StatusCode::OK, "ok"),
        };
        let problems = [self.missing, self.impaired].concat();
        let body = serde_json::json!({
            "status": status,
            "service": crate::logs::service(),
            "problems": problems,
        });
        (code, Json(body)).into_response()
    }
}

/// Knows what a service depends on.
#[derive(Default)]
pub struct Monitor {
    dependencies: Vec<Dependency>,
    figures: Vec<Ask<Vec<Figure>>>,
    last: Mutex<Last>,
    /// Whether the service could do its work at least once.
    worked: AtomicBool,
}

impl Monitor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Something without which the service cannot work.
    pub fn needs<F>(self, name: &'static str, ask: impl Fn() -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = Result<(), String>> + Send + 'static,
    {
        self.with(name, true, ask)
    }

    /// Something whose loss the service bears.
    pub fn uses<F>(self, name: &'static str, ask: impl Fn() -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = Result<(), String>> + Send + 'static,
    {
        self.with(name, false, ask)
    }

    fn with<F>(
        mut self,
        name: &'static str,
        needed: bool,
        ask: impl Fn() -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = Result<(), String>> + Send + 'static,
    {
        self.dependencies.push(Dependency {
            name,
            needed,
            ask: Box::new(move || Box::pin(ask())),
        });
        self
    }

    /// Values that are read whenever Prometheus asks.
    pub fn figures<F>(mut self, read: impl Fn() -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = Vec<Figure>> + Send + 'static,
    {
        self.figures.push(Box::new(move || Box::pin(read())));
        self
    }

    /// Asks every dependency, at most once a second.
    pub async fn readiness(&self) -> Readiness {
        let mut last = self.last.lock().await;
        if last.at.is_some_and(|at| at.elapsed() < KEEP) {
            return last.readiness.clone();
        }
        let asked = self.dependencies.iter().map(|dependency| async move {
            let answer = tokio::time::timeout(LIMIT, (dependency.ask)()).await;
            (
                dependency,
                answer.unwrap_or_else(|_| Err("no answer in time".to_string())),
            )
        });
        let mut readiness = Readiness::default();
        for (dependency, answer) in futures_util::future::join_all(asked).await {
            let name = dependency.name;
            UP.set(&[name], f64::from(u8::from(answer.is_ok())));
            let before = [&last.readiness.missing, &last.readiness.impaired]
                .iter()
                .any(|names| names.iter().any(|known| known == name));
            match answer {
                Ok(()) if before => tracing::info!(dependency = name, "answers again"),
                Ok(()) => {}
                Err(error) => {
                    if !before {
                        tracing::warn!(dependency = name, error, "does not answer");
                    }
                    let list = if dependency.needed {
                        &mut readiness.missing
                    } else {
                        &mut readiness.impaired
                    };
                    list.push(name.to_string());
                }
            }
        }
        for name in stopped_loops() {
            let name = format!("loop {name}");
            if !last.readiness.missing.contains(&name) {
                tracing::error!(name, "a loop of the service has stopped");
            }
            readiness.missing.push(name);
        }
        if STOPPING.load(Ordering::Acquire) {
            readiness.missing.push("stopping".to_string());
        }
        READY.set(&[], f64::from(u8::from(readiness.is_ready())));
        if readiness.is_ready() {
            self.worked.store(true, Ordering::Release);
        }
        *last = Last {
            at: Some(Instant::now()),
            readiness: readiness.clone(),
        };
        readiness
    }

    /// Why a load balancer should send nobody here. A service that has worked keeps
    /// its place when a dependency fails, because the others lack it too. One that
    /// has never worked may have a wrong setting, and gets nobody.
    async fn unfit(&self) -> Option<Readiness> {
        if self.worked.load(Ordering::Acquire) {
            return None;
        }
        let readiness = self.readiness().await;
        (!readiness.is_ready()).then_some(readiness)
    }

    /// The text for Prometheus.
    async fn metrics(&self) -> String {
        self.readiness().await;
        let read = futures_util::future::join_all(self.figures.iter().map(|read| read())).await;
        render(&read.concat())
    }

    /// Makes `/ready` tell the truth and opens the port, if there is one.
    pub fn start(self) -> Result<(), String> {
        STARTED.set_to_now(&[]);
        let monitor = Arc::new(self);
        let _ = MONITOR.set(Arc::clone(&monitor));
        let port = match std::env::var("METRICS_PORT") {
            Ok(port) if !port.trim().is_empty() => port
                .trim()
                .parse::<u16>()
                .map_err(|_| "METRICS_PORT must be a port number".to_string())?,
            _ => return Ok(()),
        };
        let address = SocketAddr::from((Ipv4Addr::UNSPECIFIED, port));
        let server = axum::Server::try_bind(&address)
            .map_err(|error| format!("METRICS_PORT {port}: {error}"))?
            .serve(monitor_router(monitor).into_make_service());
        tokio::spawn(async move {
            if let Err(error) = server.await {
                tracing::error!(%error, "the metrics port has closed");
            }
        });
        Ok(())
    }
}

fn monitor_router(monitor: Arc<Monitor>) -> Router {
    let asked = Arc::clone(&monitor);
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route(
            "/ready",
            get(move || {
                let monitor = Arc::clone(&asked);
                async move { monitor.readiness().await }
            }),
        )
        .route(
            "/metrics",
            get(move |RawQuery(query): RawQuery| {
                let monitor = Arc::clone(&monitor);
                async move {
                    if meant_for_another(query.as_deref(), crate::logs::service()) {
                        return StatusCode::MISDIRECTED_REQUEST.into_response();
                    }
                    (
                        [(header::CONTENT_TYPE, "text/plain; version=0.0.4")],
                        monitor.metrics().await,
                    )
                        .into_response()
                }
            }),
        )
}

/// Docker gives the address of a stopped container to the next one that starts.
/// Prometheus still knows it as the old service, which would then seem to run, with
/// the figures of another. So it says whom it wants: `?service=rust-api-gateway`,
/// the name in docker-compose.yml, for `app-api-gateway`.
fn meant_for_another(query: Option<&str>, own: &str) -> bool {
    let wanted = query
        .into_iter()
        .flat_map(|query| query.split('&'))
        .find_map(|pair| pair.strip_prefix("service="));
    let bare = |name: &str| {
        let name = name
            .strip_prefix("rust-")
            .or_else(|| name.strip_prefix("app-"))
            .unwrap_or(name);
        name.to_string()
    };
    wanted.is_some_and(|wanted| bare(wanted) != bare(own))
}

static STOPPING: AtomicBool = AtomicBool::new(false);

/// Ends when the service was told to stop and may close its port. In between
/// `/health` and `/ready` fail, so that a load balancer sends new requests elsewhere while
/// the old ones are still answered. Docker must allow more than this before it
/// kills (`stop_grace_period`).
pub async fn asked_to_stop() {
    termination().await;
    tracing::info!("told to stop");
    STOPPING.store(true, Ordering::Release);
    tokio::time::sleep(DRAIN).await;
}

#[cfg(unix)]
async fn termination() {
    use tokio::signal::unix::{signal, SignalKind};
    match signal(SignalKind::terminate()) {
        Ok(mut signal) => {
            signal.recv().await;
        }
        Err(error) => {
            tracing::error!(%error, "the signal to stop cannot be received");
            std::future::pending::<()>().await;
        }
    }
}

/// Ctrl-C ends the process at once, as ever.
#[cfg(not(unix))]
async fn termination() {
    std::future::pending::<()>().await;
}

/// The answer of `/health` if a load balancer should send nobody here.
pub(crate) async fn unfit() -> Option<Readiness> {
    if STOPPING.load(Ordering::Acquire) {
        return Some(Readiness {
            missing: vec!["stopping".to_string()],
            impaired: Vec::new(),
        });
    }
    MONITOR.get()?.unfit().await
}

/// The answer of `/ready` if the service cannot work.
pub(crate) async fn refusal() -> Option<Readiness> {
    let readiness = MONITOR.get()?.readiness().await;
    (!readiness.is_ready()).then_some(readiness)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use std::sync::atomic::Ordering::Relaxed;
    use tower::ServiceExt;

    /// All monitors of a process see the same loops, so tests with loops take turns
    /// and leave none that has stopped.
    pub(crate) static LOOPS: Mutex<()> = Mutex::const_new(());

    async fn get_text(app: &Router, path: &str) -> (StatusCode, String) {
        let request = Request::builder().uri(path).body(Body::empty()).unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn readiness_follows_what_the_service_needs() {
        let _turn = LOOPS.lock().await;
        let database = Arc::new(AtomicBool::new(true));
        let cache = Arc::new(AtomicBool::new(true));
        let ask = |state: &Arc<AtomicBool>| {
            let state = Arc::clone(state);
            move || {
                let up = state.load(Relaxed);
                async move { up.then_some(()).ok_or_else(|| "refused".to_string()) }
            }
        };
        let app = monitor_router(Arc::new(
            Monitor::new()
                .needs("test_database", ask(&database))
                .uses("test_cache", ask(&cache))
                .figures(|| async {
                    vec![Figure {
                        name: "universus_test_read_live",
                        help: "Read",
                        labels: vec![],
                        value: 5.0,
                    }]
                }),
        ));
        let after_a_moment = || tokio::time::sleep(KEEP + Duration::from_millis(50));

        let (status, body) = get_text(&app, "/ready").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("\"status\":\"ok\""), "{body}");

        cache.store(false, Relaxed);
        after_a_moment().await;
        let (status, body) = get_text(&app, "/ready").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("\"degraded\"") && body.contains("test_cache"));

        database.store(false, Relaxed);
        after_a_moment().await;
        let (status, body) = get_text(&app, "/ready").await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(body.contains("test_database") && !body.contains("refused"));
        let (status, text) = get_text(&app, "/metrics").await;
        assert_eq!(status, StatusCode::OK, "metrics are there all the same");
        for expected in [
            "universus_dependency_up{dependency=\"test_database\"} 0\n",
            "universus_dependency_up{dependency=\"test_cache\"} 0\n",
            "universus_test_read_live 5\n",
        ] {
            assert!(text.contains(expected), "{expected}\n{text}");
        }

        database.store(true, Relaxed);
        crate::work::beat("test_loop", Duration::from_millis(10));
        after_a_moment().await;
        let (status, body) = get_text(&app, "/ready").await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(body.contains("loop test_loop"), "{body}");

        crate::work::beat("test_loop", Duration::from_secs(60));
        after_a_moment().await;
        assert_eq!(get_text(&app, "/ready").await.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn a_load_balancer_keeps_a_service_that_has_worked() {
        let _turn = LOOPS.lock().await;
        let up = Arc::new(AtomicBool::new(false));
        let asked = Arc::clone(&up);
        let monitor = Monitor::new().needs("test_first", move || {
            let up = asked.load(Relaxed);
            async move { up.then_some(()).ok_or_else(|| "refused".to_string()) }
        });
        let after_a_moment = || tokio::time::sleep(KEEP + Duration::from_millis(50));

        let missing = monitor.unfit().await.expect("it has never worked").missing;
        assert!(missing.contains(&"test_first".to_string()));
        up.store(true, Relaxed);
        after_a_moment().await;
        assert!(monitor.unfit().await.is_none());

        up.store(false, Relaxed);
        after_a_moment().await;
        assert!(!monitor.readiness().await.is_ready());
        assert!(monitor.unfit().await.is_none(), "the others lack it too");
    }

    #[tokio::test]
    async fn figures_are_not_given_in_the_name_of_another_service() {
        assert!(!meant_for_another(None, "app-api-gateway"));
        assert!(!meant_for_another(
            Some("service=rust-api-gateway"),
            "app-api-gateway"
        ));
        assert!(meant_for_another(
            Some("service=rust-email-worker"),
            "app-api-gateway"
        ));

        let app = monitor_router(Arc::new(Monitor::new()));
        let (status, text) = get_text(&app, "/metrics?service=rust-email-worker").await;
        assert_eq!(status, StatusCode::MISDIRECTED_REQUEST);
        assert!(text.is_empty(), "{text}");
        assert_eq!(get_text(&app, "/metrics").await.0, StatusCode::OK);
    }

    #[tokio::test(start_paused = true)]
    async fn a_dependency_that_hangs_counts_as_gone() {
        let monitor = Monitor::new().needs("test_hanging", std::future::pending);
        let readiness = monitor.readiness().await;
        assert!(readiness.missing.contains(&"test_hanging".to_string()));
    }
}
