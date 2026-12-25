//! One authenticated connection for admin reads and change signals. No staff
//! data is broadcast. Every read goes back through the permission checks.
use crate::session::{self, Visitor};
use crate::site::{Inner, Visit};
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::FromRequestParts;
use axum::http::{header, Request, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    id: u32,
    path: String,
    shard: Option<String>,
    universe: Option<String>,
}

pub(crate) async fn upgrade(site: Arc<Inner>, visit: Visit, request: Request<Body>) -> Response {
    if visit
        .headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        != Some(site.config.site_url.origin().as_str())
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let (mut parts, _) = request.into_parts();
    let Ok(ws) = WebSocketUpgrade::from_request_parts(&mut parts, &()).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Visitor::Staff(staff) = session::visitor(&site, &visit).await else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let lifetime = Duration::from_secs(staff.times.ends_in_seconds.max(0) as u64);
    ws.max_message_size(16384)
        .max_frame_size(16384)
        .on_upgrade(move |socket| async move {
            let _ = tokio::time::timeout(lifetime, run(site, visit, socket)).await;
        })
}

async fn run(site: Arc<Inner>, visit: Visit, mut socket: WebSocket) {
    let mut updates = site.updates.subscribe();
    let mut heartbeat = tokio::time::interval(Duration::from_secs(5));
    let segment = visit.base.trim_start_matches('/');
    let mut reads = tokio::task::JoinSet::new();
    let mut tab = String::new();
    loop {
        let outgoing = tokio::select! {
            _ = heartbeat.tick() => {
                if !site.address.matches(segment) { break; }
                Message::Ping(Vec::new())
            },
            signal = updates.recv() => {
                if matches!(signal, Ok(ref sender) if !tab.is_empty() && *sender == tab) { continue; }
                Message::Text("changed".into())
            },
            Some(result) = reads.join_next(), if !reads.is_empty() => {
                let Ok(Some(message)) = result else { break; };
                Message::Text(message)
            },
            input = socket.recv() => {
                match input {
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    Some(Ok(Message::Text(text))) if text.starts_with("tab:") && tab.is_empty() => {
                        tab = text[4..].chars().take(64).collect();
                        continue;
                    }
                    Some(Ok(Message::Text(text))) if reads.len() < 24 => {
                        let Ok(read) = serde_json::from_str::<Read>(&text) else { break; };
                        let child = Visit {
                            base: visit.base.clone(), path: read.path.clone(),
                            method: axum::http::Method::GET, headers: visit.headers.clone(),
                            client_address: visit.client_address.clone(), game_url: visit.game_url.clone(), locale: visit.locale,
                        };
                        reads.spawn(answer(site.clone(), child, read));
                        continue;
                    }
                    _ => break,
                }
            },
        };
        if !matches!(
            tokio::time::timeout(Duration::from_secs(5), socket.send(outgoing)).await,
            Ok(Ok(()))
        ) {
            break;
        }
    }
}

async fn answer(site: Arc<Inner>, mut visit: Visit, read: Read) -> Option<String> {
    let uri = read.path.parse::<Uri>().ok()?;
    if uri.scheme().is_some()
        || uri.authority().is_some()
        || !uri.path().starts_with("/api/admin/")
        || !site
            .address
            .confirm(visit.base.trim_start_matches('/'))
            .await
            .ok()?
    {
        return None;
    }
    for (name, value) in [
        ("x-universus-universe", read.universe),
        ("x-universus-shard", read.shard),
    ] {
        visit.headers.remove(name);
        if let Some(value) = value {
            visit.headers.insert(name, value.parse().ok()?);
        }
    }
    visit.headers.insert(
        header::ACCEPT,
        axum::http::HeaderValue::from_static("application/json"),
    );
    let request = Request::get(uri.clone()).body(Body::empty()).ok()?;
    let response = crate::proxy::forward(&site, &visit, uri.path(), request).await;
    let (parts, body) = response.into_parts();
    let bytes = hyper::body::to_bytes(body).await.ok()?;
    let retry = parts
        .headers
        .get(header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok());
    Some(json!({"id":read.id, "status":parts.status.as_u16(), "retry":retry, "body":std::str::from_utf8(&bytes).ok()?}).to_string())
}
