//! Combat and espionage reports. Built by R3.

use axum::Router;

use crate::authorization::RouteAuthorization;

pub const POLICIES: &[RouteAuthorization] = &[];

pub fn router() -> Router {
    Router::new()
}
