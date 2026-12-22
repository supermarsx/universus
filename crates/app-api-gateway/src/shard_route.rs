//! Shard selection. Passes everything through until SH1 adds the routing.
//!
//! Runs after authorization and before handlers, so it can replace the
//! `Extension<Option<Database>>` a handler receives with the pool of the shard
//! that holds the caller's universe.

use axum::body::Body;
use axum::http::Request;
use axum::middleware::Next;
use axum::response::Response;

pub async fn route_to_shard(request: Request<Body>, next: Next<Body>) -> Response {
    next.run(request).await
}
