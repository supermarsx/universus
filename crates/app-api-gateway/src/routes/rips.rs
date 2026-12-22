//! `/api/rips` is withdrawn. A moon is destroyed by the fleet mission "destroy"
//! only (MOO-036), and `/api/moons/destroy-chance` tells its chance.

use axum::Router;

use crate::authorization::RouteAuthorization;

pub const POLICIES: &[RouteAuthorization] = &[];

pub fn router() -> Router {
    Router::new()
}
