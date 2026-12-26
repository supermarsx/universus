//! What every HTTP service does with each request: give it an id, count it, time
//! it and write one line about it.

use std::future::Future;
use std::time::Instant;

use axum::body::{Body, HttpBody};
use axum::extract::MatchedPath;
use axum::http::{HeaderValue, Method, Request};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::Router;
use tracing::Instrument;

use crate::metrics::{Counter, Gauge, Histogram};
use crate::monitor::{self, Readiness};
use crate::rest::arriving;

/// Carries the id from service to service.
pub const REQUEST_ID_HEADER: &str = "x-request-id";
/// Stands for every path that no route has. The path itself may be a secret.
pub const UNMATCHED: &str = "unmatched";

/// Put into the extensions of a response, this is the name of its route. For
/// what has no route of its own in the router.
#[derive(Debug, Clone, Copy)]
pub struct Route(pub &'static str);

static REQUESTS: Counter = Counter::new(
    "universus_http_requests_total",
    "Requests answered, by the pattern of the route",
    &["route", "method", "status"],
);
static SECONDS: Histogram = Histogram::new(
    "universus_http_request_seconds",
    "Time until the answer began",
    &["route"],
);
static IN_FLIGHT: Gauge = Gauge::new(
    "universus_http_requests_in_flight",
    "Requests that wait for an answer",
    &[],
);

tokio::task_local! {
    static CURRENT: Current;
}

#[derive(Clone)]
struct Current {
    id: String,
    span: tracing::Span,
}

/// The id of the request or run that this task works for, to be sent on in
/// [`REQUEST_ID_HEADER`].
pub fn request_id() -> Option<String> {
    CURRENT.try_with(|current| current.id.clone()).ok()
}

/// Adds the universe to every further line of this request.
pub fn note_universe(universe_id: i64) {
    let _ = CURRENT.try_with(|current| {
        current.span.record("universe_id", universe_id);
    });
}

/// Capture the request before spawning work. Each branch has its own span
/// so a universe recorded on one branch cannot label the rest of the batch.
pub fn branch<T>(work: impl Future<Output = T>) -> impl Future<Output = T> {
    let id = request_id().unwrap_or_else(new_id);
    with_new_id(span(&id), id, work)
}

/// An id of another service is kept if it looks like one of ours, so that nobody
/// can write into the logs with it.
pub fn accept_request_id(received: Option<&str>) -> String {
    received
        .filter(|id| {
            id.len() == 32
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
        .map_or_else(new_id, str::to_string)
}

fn new_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

/// Runs `work` with an id of its own. For what starts without a request.
pub(crate) async fn with_new_id<T>(
    span: tracing::Span,
    id: String,
    work: impl Future<Output = T>,
) -> T {
    let current = Current {
        id,
        span: span.clone(),
    };
    CURRENT.scope(current, work.instrument(span)).await
}

pub(crate) fn span(id: &str) -> tracing::Span {
    // As an error span it is there whatever level the logs have.
    tracing::error_span!(
        "request",
        request_id = id,
        universe_id = tracing::field::Empty
    )
}

/// How many requests wait for an answer.
pub(crate) fn in_flight() -> u64 {
    IN_FLIGHT.value(&[]) as u64
}

struct InFlight;

impl InFlight {
    fn start() -> Self {
        IN_FLIGHT.add(&[], 1.0);
        Self
    }
}

/// Also when the client goes away and the work is dropped.
impl Drop for InFlight {
    fn drop(&mut self) {
        IN_FLIGHT.add(&[], -1.0);
    }
}

fn method_label(method: &str) -> &str {
    match method {
        "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS" => method,
        _ => "other",
    }
}

/// Answers one request. `route` is the pattern and never the path. For servers
/// that [`observe`] does not fit.
pub async fn track<T>(
    route: &str,
    method: &str,
    id: String,
    outcome: impl FnOnce(&T) -> (u16, Option<Route>),
    work: impl Future<Output = T>,
) -> T {
    let start = Instant::now();
    let method = method_label(method);
    let span = span(&id);
    let line = span.clone();
    let in_flight = InFlight::start();
    let answer = with_new_id(span, id, work).await;
    drop(in_flight);
    let took = start.elapsed();
    let (status, named) = outcome(&answer);
    let route = named.map_or(route, |Route(name)| name);
    REQUESTS.add(&[route, method, &status.to_string()], 1);
    SECONDS.observe(&[route], took);
    let milliseconds = took.as_secs_f64() * 1_000.0;
    line.in_scope(|| {
        if status >= 500 {
            tracing::warn!(route, method, status, milliseconds, "request failed");
        } else if matches!(route, "/health" | "/ready") {
            tracing::debug!(route, method, status, milliseconds, "request answered");
        } else {
            tracing::info!(route, method, status, milliseconds, "request answered");
        }
    });
    answer
}

/// Why `/ready` or `/health` must not say that all is well: [`crate::Monitor`]
/// knows that something the service needs is missing, or the service is stopping.
/// A load balancer asks `/health`, which forgives what is missing once the service
/// has worked: a database that is down is no reason to send players to nobody.
pub async fn refusal(route: &str) -> Option<Readiness> {
    match route {
        "/ready" => monitor::refusal().await,
        "/health" => monitor::unfit().await,
        _ => None,
    }
}

/// To be put around all other layers of a service. See [`refusal`].
pub fn observe(app: Router) -> Router {
    app.layer(middleware::from_fn(answer))
}

async fn answer(mut request: Request<Body>, next: Next<Body>) -> Response {
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or_else(|| UNMATCHED.to_string(), |path| path.as_str().to_string());
    let method = request.method().clone();
    let received = request
        .headers()
        .get(REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok());
    let id = accept_request_id(received);
    let header = HeaderValue::from_str(&id).ok();
    if let Some(header) = header.clone() {
        // Whoever passes the headers on passes the id on.
        request.headers_mut().insert(REQUEST_ID_HEADER, header);
    }
    let mut rest = None;
    if !request.body().is_end_stream() {
        let (head, body) = request.into_parts();
        let (body, left) = arriving(body);
        rest = Some(left);
        request = Request::from_parts(head, Body::wrap_stream(body));
    }
    let work = async {
        if method == Method::GET {
            if let Some(refusal) = refusal(&route).await {
                return refusal.into_response();
            }
        }
        next.run(request).await
    };
    let mut response = track(
        &route,
        method.as_str(),
        id,
        |response: &Response| {
            let named = response.extensions().get::<Route>().copied();
            (response.status().as_u16(), named)
        },
        work,
    )
    .await;
    if let Some(header) = header {
        response.headers_mut().insert(REQUEST_ID_HEADER, header);
    }
    if let Some(rest) = rest {
        rest.forget().await;
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use axum::routing::get;
    use tower::ServiceExt;

    async fn ask(app: &Router, path: &str, id: Option<&str>) -> (StatusCode, String, String) {
        let mut request = Request::builder().uri(path);
        if let Some(id) = id {
            request = request.header(REQUEST_ID_HEADER, id);
        }
        let response = app
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let returned = response.headers()[REQUEST_ID_HEADER]
            .to_str()
            .unwrap()
            .to_string();
        let status = response.status();
        let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
        (status, returned, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn requests_are_counted_by_route_and_keep_a_proper_id() {
        let app = observe(Router::new().route(
            "/api/observed/:id",
            get(|| async {
                note_universe(3);
                request_id().unwrap_or_default()
            }),
        ));
        let ours = "0123456789abcdef0123456789abcdef";
        let (status, returned, seen) = ask(&app, "/api/observed/911", Some(ours)).await;
        assert_eq!((status, returned.as_str()), (StatusCode::OK, ours));
        assert_eq!(seen, ours, "the handler sends the same id on");

        for bad in [
            None,
            Some("anna@example.com"),
            Some("0123456789ABCDEF0123456789ABCDEF"),
        ] {
            let (_, returned, seen) = ask(&app, "/api/observed/912", bad).await;
            assert_eq!(returned, seen);
            assert_eq!(accept_request_id(Some(&returned)), returned);
            assert_ne!(Some(returned.as_str()), bad);
        }

        let secret = "/k3v9x2m1q8w7e6r5t4y3u2i1o0p9a8s7/login";
        assert_eq!(ask(&app, secret, None).await.0, StatusCode::NOT_FOUND);

        let text = crate::metrics::render(&[]);
        assert!(text.contains(
            "universus_http_requests_total{route=\"/api/observed/:id\",method=\"GET\",status=\"200\"} 4\n"
        ));
        assert!(text.contains("route=\"unmatched\",method=\"GET\",status=\"404\"} 1\n"));
        assert!(
            text.contains("universus_http_request_seconds_count{route=\"/api/observed/:id\"} 4\n")
        );
        // The values themselves may have any digits; what must not tell are the labels.
        // Not those of the tests beside this one: one of them makes labels of all numbers.
        let labels: Vec<&str> = text
            .lines()
            .filter(|line| !line.starts_with("universus_test_"))
            .filter_map(|line| Some(line.split_once('{')?.1.rsplit_once('}')?.0))
            .collect();
        assert!(labels.len() > 3, "{text}");
        for told in ["k3v9x2m1", "911", "912"] {
            assert!(!labels.iter().any(|label| label.contains(told)), "{told}");
        }
        assert!(request_id().is_none());
    }

    #[tokio::test]
    async fn a_request_that_is_given_up_is_no_longer_in_flight() {
        let before = IN_FLIGHT.value(&[]);
        let work = track(
            "/slow",
            "GET",
            new_id(),
            |_: &()| (200, None),
            std::future::pending(),
        );
        let _ = tokio::time::timeout(std::time::Duration::from_millis(20), work).await;
        assert_eq!(IN_FLIGHT.value(&[]), before);
    }
}
