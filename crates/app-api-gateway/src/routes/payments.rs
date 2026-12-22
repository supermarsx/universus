//! Payments. Built by C2.

use axum::Router;

use crate::authorization::RouteAuthorization;

pub const POLICIES: &[RouteAuthorization] = &[];

pub fn router() -> Router {
    Router::new()
}
