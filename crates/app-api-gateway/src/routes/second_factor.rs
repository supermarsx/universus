//! Second factor enrolment and challenge. Built by R4.

use axum::Router;

use crate::authorization::RouteAuthorization;

pub const POLICIES: &[RouteAuthorization] = &[];

pub fn router() -> Router {
    Router::new()
}
