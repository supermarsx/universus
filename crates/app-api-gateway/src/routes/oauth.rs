//! OAuth and OpenID Connect sign-in. Built by I2.

use axum::Router;

use crate::authorization::RouteAuthorization;

pub const POLICIES: &[RouteAuthorization] = &[];

pub fn router() -> Router {
    Router::new()
}
