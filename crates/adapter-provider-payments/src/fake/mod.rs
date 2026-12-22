//! Local fake gateways, written from each gateway's documentation.
//!
//! They keep payments in memory, check what they are sent, and produce signed
//! webhooks. They exist for tests and local journeys. All keys here are made
//! up; the certificate was generated for this crate and is trusted by nobody.

mod adyen;
mod mollie;
mod paypal;
mod stripe;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{Request, Response, StatusCode};
use axum::Router;
use serde_json::{json, Value};

pub use adyen::FakeAdyen;
pub use mollie::FakeMollie;
pub use paypal::FakePayPal;
pub use stripe::FakeStripe;

/// A webhook as the gateway would send it.
#[derive(Debug, Clone)]
pub struct SignedWebhook {
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl SignedWebhook {
    pub fn request(&self) -> crate::WebhookRequest<'_> {
        crate::WebhookRequest {
            headers: &self.headers,
            body: &self.body,
        }
    }

    /// Replaces a header.
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.retain(|(key, _)| key != name);
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }
}

/// Something that goes wrong with the next request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// Answers with this status and does nothing.
    Refuse(u16),
    /// Does the work, then answers 500.
    WorkThenFail,
    /// Does the work, then answers too late.
    WorkThenHang,
    /// Does the work, then answers slowly but in time.
    WorkThenWait(Duration),
    /// Answers with a redirect to this address.
    Redirect(String),
    /// Answers 200 with this body and does nothing.
    Answer(Value),
}

/// A request as the fake received it.
#[derive(Debug, Clone)]
pub struct Received {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl Received {
    fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", String::as_str)
    }

    pub(crate) fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    pub(crate) fn form(&self) -> HashMap<String, String> {
        url::form_urlencoded::parse(&self.body)
            .into_owned()
            .collect()
    }

    fn segments(&self) -> Vec<&str> {
        self.path
            .split('/')
            .filter(|part| !part.is_empty())
            .collect()
    }
}

type Reply = (u16, Value);

/// What each fake implements.
trait Behaviour: Send + 'static {
    const IDEMPOTENCY_HEADER: &'static str;

    fn handle(&mut self, request: &Received) -> Reply;

    /// For answers that are not JSON.
    fn raw(&mut self, _request: &Received) -> Option<Vec<u8>> {
        None
    }
}

struct State<B> {
    behaviour: B,
    faults: VecDeque<Fault>,
    received: Vec<Received>,
    /// Key to request and first answer.
    answered: HashMap<String, (String, Vec<u8>, Reply)>,
}

/// A running fake. It stops when it is dropped.
pub struct Server<B> {
    base_url: String,
    state: Arc<Mutex<State<B>>>,
    task: tokio::task::JoinHandle<()>,
}

impl<B> Drop for Server<B> {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[allow(private_bounds)]
impl<B: Behaviour> Server<B> {
    async fn start(create: impl FnOnce(&str) -> B) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free local port");
        listener
            .set_nonblocking(true)
            .expect("a non-blocking listener");
        let address = listener.local_addr().expect("a bound address");
        let base_url = format!("http://{address}");
        let state = Arc::new(Mutex::new(State {
            behaviour: create(&base_url),
            faults: VecDeque::new(),
            received: Vec::new(),
            answered: HashMap::new(),
        }));
        let shared = state.clone();
        let app =
            Router::new().fallback(move |request: Request<Body>| answer(shared.clone(), request));
        let server = axum::Server::from_tcp(listener)
            .expect("a usable listener")
            .serve(app.into_make_service());
        let task = tokio::spawn(async move {
            let _ = server.await;
        });
        Self {
            base_url,
            state,
            task,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<B>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Queues faults for the next requests, one each.
    pub fn fail_next(&self, faults: impl IntoIterator<Item = Fault>) {
        self.lock().faults.extend(faults);
    }

    /// Every request so far, refused ones included.
    pub fn received(&self) -> Vec<Received> {
        self.lock().received.clone()
    }
}

async fn answer<B: Behaviour>(
    state: Arc<Mutex<State<B>>>,
    request: Request<Body>,
) -> Response<Body> {
    let (parts, body) = request.into_parts();
    let body: Bytes = read(body).await;
    let received = Received {
        method: parts.method.to_string(),
        path: parts.uri.path().to_owned(),
        query: url::form_urlencoded::parse(parts.uri.query().unwrap_or_default().as_bytes())
            .into_owned()
            .collect(),
        headers: parts
            .headers
            .iter()
            .map(|(name, value)| {
                let value = value.to_str().unwrap_or_default().to_owned();
                (name.to_string(), value)
            })
            .collect(),
        body: body.to_vec(),
    };

    let (response, wait) = {
        let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
        state.received.push(received.clone());
        let fault = state.faults.pop_front();
        match fault {
            Some(Fault::Refuse(status)) => (respond(status, b"{}".to_vec()), None),
            Some(Fault::Answer(body)) => (respond(200, body.to_string().into_bytes()), None),
            Some(Fault::Redirect(target)) => {
                let mut response = respond(302, Vec::new());
                if let Ok(target) = target.parse() {
                    response.headers_mut().insert("location", target);
                }
                (response, None)
            }
            fault => {
                let response = match state.behaviour.raw(&received) {
                    Some(raw) => respond(200, raw),
                    None => {
                        let (status, body) = state.work(&received);
                        respond(status, body.to_string().into_bytes())
                    }
                };
                match fault {
                    Some(Fault::WorkThenFail) => (respond(500, b"{}".to_vec()), None),
                    Some(Fault::WorkThenHang) => (response, Some(Duration::from_secs(60))),
                    Some(Fault::WorkThenWait(time)) => (response, Some(time)),
                    _ => (response, None),
                }
            }
        }
    };
    if let Some(time) = wait {
        tokio::time::sleep(time).await;
    }
    response
}

impl<B: Behaviour> State<B> {
    /// Repeats the first answer for a repeated key, and refuses a key that
    /// comes back with other contents, as all four gateways describe it.
    fn work(&mut self, request: &Received) -> Reply {
        let key = request.header(B::IDEMPOTENCY_HEADER).to_owned();
        if request.method != "POST" || key.is_empty() {
            return self.behaviour.handle(request);
        }
        if let Some((path, body, reply)) = self.answered.get(&key) {
            return if *path == request.path && *body == request.body {
                reply.clone()
            } else {
                (400, json!({ "name": "IDEMPOTENCY_KEY_REUSED" }))
            };
        }
        let reply = self.behaviour.handle(request);
        if reply.0 < 300 {
            let entry = (request.path.clone(), request.body.clone(), reply.clone());
            self.answered.insert(key, entry);
        }
        reply
    }
}

fn respond(status: u16, body: Vec<u8>) -> Response<Body> {
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    response
}

fn text(value: &Value, path: &str) -> String {
    value
        .pointer(path)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

async fn read(mut body: Body) -> Bytes {
    use axum::body::HttpBody;
    let mut all = Vec::new();
    while let Some(Ok(chunk)) = body.data().await {
        all.extend_from_slice(&chunk);
    }
    all.into()
}
