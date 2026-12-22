use axum::body::Body;
use axum::extract::State;
use axum::http::{header::AUTHORIZATION, Request, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use axum::Router;

use crate::response::error;
use crate::state::AppState;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum AdminPolicy {
    Public,
    /// A signed access token with the admin role.
    Admin,
    /// An admin whose session, tenant and role are confirmed in the database.
    LiveTenantAdmin,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct RoutePolicy {
    pub method: &'static str,
    pub path: &'static str,
    pub policy: AdminPolicy,
}

impl RoutePolicy {
    pub const fn new(method: &'static str, path: &'static str, policy: AdminPolicy) -> Self {
        Self {
            method,
            path,
            policy,
        }
    }
}

pub const POLICIES: &[RoutePolicy] = &[];

pub fn router() -> Router<AppState> {
    Router::new()
}

/// Accepts an admin whose session is live right now. The role comes from the
/// database, not from the token.
pub async fn require_admin_auth(
    State(state): State<AppState>,
    mut request: Request<Body>,
    next: Next<Body>,
) -> Response {
    let Some(authorization) = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(platform_auth::extract_bearer_token)
    else {
        return error(StatusCode::UNAUTHORIZED, "Unauthorized");
    };

    let config = platform_auth::AuthConfig::from_env();
    let user = match platform_auth::authenticate_session(
        &config,
        &state,
        authorization,
        platform_auth::SessionRequirement::default(),
    )
    .await
    {
        Ok(accepted) => accepted.user(),
        Err(rejection) => {
            if let platform_auth::SessionRejection::Unavailable(cause) = &rejection {
                tracing::error!(%cause, "session check failed");
            }
            let status =
                StatusCode::from_u16(rejection.status()).unwrap_or(StatusCode::UNAUTHORIZED);
            return error(status, rejection.message());
        }
    };
    if platform_auth::require_role(&user, platform_auth::UserRole::Admin).is_err() {
        return error(StatusCode::FORBIDDEN, "Forbidden");
    }

    request.extensions_mut().insert(user);
    next.run(request).await
}
