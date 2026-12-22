use axum::Router;

use crate::auth::RoutePolicy;
use crate::state::AppState;

pub const POLICIES: &[RoutePolicy] = &[];

pub fn router() -> Router<AppState> {
    Router::new()
}
