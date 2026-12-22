//! A language model on this machine that says what a test wants.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::{LlmConfig, ProviderKind};

pub const API_KEY: &str = "fake-model-key";

pub struct Script {
    /// The text of the answer.
    pub says: String,
    /// Another reason to stop than the normal one.
    pub stops: Option<&'static str>,
    pub status: u16,
    pub waits: Duration,
    /// Where the answer redirects to.
    pub redirect: Option<String>,
    pub requests: Vec<Value>,
    pub headers: Vec<HeaderMap>,
}

#[derive(Clone)]
pub struct FakeModel {
    pub base: String,
    script: Arc<Mutex<Script>>,
}

impl FakeModel {
    pub async fn start() -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
        let base = format!("http://{}", listener.local_addr().expect("an address"));
        let script = Arc::new(Mutex::new(Script {
            says: json!({"score": 60, "opinion": "The transfers go one way."}).to_string(),
            stops: None,
            status: 200,
            waits: Duration::ZERO,
            redirect: None,
            requests: Vec::new(),
            headers: Vec::new(),
        }));
        let model = Self {
            base,
            script: script.clone(),
        };
        let router = Router::new().fallback(answer).with_state(model.clone());
        let server = axum::Server::from_tcp(listener)
            .expect("the port")
            .serve(router.into_make_service());
        tokio::spawn(server);
        model
    }

    pub fn script(&self) -> MutexGuard<'_, Script> {
        self.script.lock().expect("the script")
    }

    pub fn config(&self, provider: ProviderKind) -> LlmConfig {
        LlmConfig {
            provider,
            model: match provider {
                ProviderKind::Anthropic => crate::DEFAULT_ANTHROPIC_MODEL,
                ProviderKind::Generic => "local-model",
            }
            .to_string(),
            endpoint: format!("{}/{}", self.base, provider.as_str()),
            api_key: Some(Zeroizing::new(API_KEY.to_string())),
            allow_private: true,
            timeout: Duration::from_secs(5),
            daily_limit: 50,
            max_tokens: 4_000,
        }
    }
}

async fn answer(
    State(model): State<FakeModel>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    Json(request): Json<Value>,
) -> Response {
    let (says, stops, status, waits, redirect) = {
        let mut script = model.script();
        script.requests.push(request);
        script.headers.push(headers);
        (
            script.says.clone(),
            script.stops,
            script.status,
            script.waits,
            script.redirect.clone(),
        )
    };
    tokio::time::sleep(waits).await;
    if let Some(target) = redirect {
        return (StatusCode::TEMPORARY_REDIRECT, [(header::LOCATION, target)]).into_response();
    }
    let body = if uri.path() == "/anthropic" {
        json!({
            "type": "message",
            "stop_reason": stops.unwrap_or("end_turn"),
            "content": [{"type": "thinking", "thinking": ""}, {"type": "text", "text": says}],
            "usage": {"input_tokens": 700, "output_tokens": 90},
        })
    } else {
        json!({
            "choices": [{"finish_reason": stops.unwrap_or("stop"),
                         "message": {"role": "assistant", "content": says}}],
            "usage": {"prompt_tokens": 700, "completion_tokens": 90},
        })
    };
    (StatusCode::from_u16(status).expect("a status"), Json(body)).into_response()
}
