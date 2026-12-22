//! Request rate limits. Passes everything through until X1 adds the limits.
//!
//! Runs after authorization, so validated claims are in the request extensions,
//! and before shard selection, so a refused request never touches a shard.

use axum::body::Body;
use axum::http::Request;
use axum::middleware::Next;
use axum::response::Response;

pub async fn enforce_rate_limits(request: Request<Body>, next: Next<Body>) -> Response {
    next.run(request).await
}
