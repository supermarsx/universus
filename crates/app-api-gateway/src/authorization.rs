use axum::body::Body;
use axum::extract::MatchedPath;
use axum::http::{header, HeaderValue, Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::{Json, RequestExt};
use serde::Serialize;

use crate::auth_guard::BearerToken;
use crate::response::Rejection;
use crate::routes::POLICY_GROUPS;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum ActorPolicy {
    /// Liveness, authentication entry points and public discovery.
    Public,
    /// Signed human actors. Moderator and admin tiers retain normal player
    /// access; service identities do not inherit player data access.
    Player,
    /// Administrative and operational data.
    Admin,
    /// Irreversible or broad operational changes require the top human tier.
    SuperAdmin,
    Service {
        scope: &'static str,
    },
    /// Trusted service writers may grant outcomes and enqueue internal work;
    /// admins retain an intentional manual recovery path.
    AdminOrService {
        scope: &'static str,
    },
    /// Signed-subject ownership. The numeric bridge supports both legacy numeric
    /// subjects and current string account ids without trusting a
    /// caller-supplied user id.
    SelfOrAdminPath {
        parameter: &'static str,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct RouteAuthorization {
    pub method: &'static str,
    pub path: &'static str,
    pub policy: ActorPolicy,
}

macro_rules! rule {
    ($method:literal, $path:literal, $policy:expr) => {
        $crate::authorization::RouteAuthorization {
            method: $method,
            path: $path,
            policy: $policy,
        }
    };
}
pub(crate) use rule;

/// Exhaustive authorization contract for every gateway route, assembled from
/// the `POLICIES` each route module declares next to its `router()`.
///
/// Runtime enforcement fails closed for any matched route absent from this
/// table. A source-coverage test independently scans every router declaration
/// and ensures this table cannot drift when routes are added or removed.
pub const ROUTE_AUTHORIZATION: &[RouteAuthorization] =
    &assemble::<{ policy_count(POLICY_GROUPS) }>(POLICY_GROUPS);

const fn policy_count(groups: &[&[RouteAuthorization]]) -> usize {
    let mut count = 0;
    let mut group = 0;
    while group < groups.len() {
        count += groups[group].len();
        group += 1;
    }
    count
}

const fn assemble<const COUNT: usize>(
    groups: &[&[RouteAuthorization]],
) -> [RouteAuthorization; COUNT] {
    let mut table = [RouteAuthorization {
        method: "",
        path: "",
        policy: ActorPolicy::SuperAdmin,
    }; COUNT];
    let mut next = 0;
    let mut group = 0;
    while group < groups.len() {
        let mut entry = 0;
        while entry < groups[group].len() {
            table[next] = groups[group][entry];
            next += 1;
            entry += 1;
        }
        group += 1;
    }
    table
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ActorRole {
    Player,
    Moderator,
    Admin,
    SuperAdmin,
    Service,
}

impl ActorRole {
    fn from_claim(role: &str) -> Option<Self> {
        match role.trim().to_ascii_lowercase().as_str() {
            "player" => Some(Self::Player),
            "moderator" => Some(Self::Moderator),
            "admin" => Some(Self::Admin),
            "superadmin" => Some(Self::SuperAdmin),
            "service" => Some(Self::Service),
            _ => None,
        }
    }

    fn is_human(self) -> bool {
        !matches!(self, Self::Service)
    }

    fn is_admin(self) -> bool {
        matches!(self, Self::Admin | Self::SuperAdmin)
    }
}

#[derive(Serialize)]
struct AuthorizationError {
    success: bool,
    error: &'static str,
}

pub async fn enforce_route_authorization(mut request: Request<Body>, next: Next<Body>) -> Response {
    let Some(matched_path) = request
        .extensions()
        .get::<MatchedPath>()
        .map(|path| path.as_str().to_string())
    else {
        return next.run(request).await;
    };

    let method = effective_method(request.method());
    let Some(rule) = ROUTE_AUTHORIZATION
        .iter()
        .find(|rule| rule.method == method && rule.path == matched_path.as_str())
    else {
        let allowed = allowed_methods(&matched_path);
        if !allowed.is_empty() {
            let mut response =
                authorization_response(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed");
            if let Ok(allowed) = HeaderValue::from_str(&allowed.join(", ")) {
                response.headers_mut().insert(header::ALLOW, allowed);
            }
            return response;
        }
        return authorization_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Route authorization policy is not configured",
        );
    };

    if rule.policy == ActorPolicy::Public {
        return next.run(request).await;
    }

    if let Err(refusal) = request.extract_parts::<BearerToken>().await {
        return refused_by_guard(refusal);
    }

    let Some(claims) = request.extensions().get::<platform_auth::Claims>() else {
        return authorization_response(StatusCode::UNAUTHORIZED, "Unauthorized");
    };
    let Some(role) = ActorRole::from_claim(&claims.role) else {
        return authorization_response(StatusCode::FORBIDDEN, "Forbidden");
    };

    let allowed = match rule.policy {
        ActorPolicy::Public => true,
        ActorPolicy::Player => claims.is_access_token() && role.is_human(),
        ActorPolicy::Admin => claims.is_access_token() && role.is_admin(),
        ActorPolicy::SuperAdmin => claims.is_access_token() && role == ActorRole::SuperAdmin,
        ActorPolicy::Service { scope } => claims.is_service_token() && claims.has_scope(scope),
        ActorPolicy::AdminOrService { scope } => {
            (claims.is_access_token() && role.is_admin())
                || (claims.is_service_token() && claims.has_scope(scope))
        }
        ActorPolicy::SelfOrAdminPath { parameter } => {
            claims.is_access_token()
                && (role.is_admin()
                    || (role.is_human()
                        && path_parameter(&matched_path, request.uri().path(), parameter)
                            .and_then(|value| value.parse::<i64>().ok())
                            .is_some_and(|requested| {
                                subject_matches_numeric(&claims.sub, requested)
                            })))
        }
    };

    if !allowed {
        return authorization_response(StatusCode::FORBIDDEN, "Forbidden");
    }

    next.run(request).await
}

/// The guard explains a restricted account (403) and an outage (503). Anything
/// else it may answer becomes a plain refusal.
fn refused_by_guard(refusal: Response) -> Response {
    match refusal.status() {
        StatusCode::FORBIDDEN | StatusCode::SERVICE_UNAVAILABLE => refusal,
        _ => authorization_response(StatusCode::UNAUTHORIZED, "Unauthorized"),
    }
}

/// Methods of a path that has a policy, for the `Allow` header.
fn allowed_methods(path: &str) -> Vec<&'static str> {
    let mut methods = Vec::new();
    for rule in ROUTE_AUTHORIZATION.iter().filter(|rule| rule.path == path) {
        methods.push(rule.method);
        if rule.method == "GET" {
            methods.push("HEAD");
        }
    }
    methods
}

fn effective_method(method: &Method) -> &str {
    if *method == Method::HEAD {
        "GET"
    } else {
        method.as_str()
    }
}

fn path_parameter<'a>(template: &str, actual: &'a str, parameter: &str) -> Option<&'a str> {
    let wanted = format!(":{parameter}");
    template
        .trim_matches('/')
        .split('/')
        .zip(actual.trim_matches('/').split('/'))
        .find_map(|(template_segment, actual_segment)| {
            (template_segment == wanted).then_some(actual_segment)
        })
}

pub fn numeric_subject(subject: &str) -> i64 {
    subject
        .parse::<i64>()
        .ok()
        .filter(|value| *value > 0)
        .unwrap_or_else(|| platform_auth::stable_numeric_subject_id(subject) as i64)
}

pub fn subject_matches_numeric(subject: &str, requested: i64) -> bool {
    requested > 0 && numeric_subject(subject) == requested
}

/// Resolve an optional legacy numeric user selector without allowing a human
/// caller to switch away from the signed subject. Admins may intentionally
/// select another account; service identities must use a service-only writer.
pub fn effective_numeric_user_id(
    user: &platform_auth::AuthUser,
    requested: Option<i64>,
) -> Result<i64, Rejection> {
    let Some(role) = ActorRole::from_claim(&user.role) else {
        return Err(authorization_response(StatusCode::FORBIDDEN, "Forbidden").into());
    };
    let own_user_id = numeric_subject(&user.user_id);
    let selected = requested.unwrap_or(own_user_id);

    if user.token_purpose == platform_auth::TOKEN_PURPOSE_ACCESS
        && (role.is_admin() || (role.is_human() && selected == own_user_id))
    {
        Ok(selected)
    } else {
        Err(authorization_response(StatusCode::FORBIDDEN, "Forbidden").into())
    }
}

fn authorization_response(status: StatusCode, error: &'static str) -> Response {
    (
        status,
        Json(AuthorizationError {
            success: false,
            error,
        }),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::Path;

    use super::*;

    #[tokio::test]
    async fn only_the_known_refusals_of_the_guard_are_passed_on() {
        for (answer, expected) in [
            (StatusCode::FORBIDDEN, StatusCode::FORBIDDEN),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            (StatusCode::UNAUTHORIZED, StatusCode::UNAUTHORIZED),
            // Not answers the guard gives today: still refused, cause unsaid.
            (StatusCode::OK, StatusCode::UNAUTHORIZED),
            (StatusCode::INTERNAL_SERVER_ERROR, StatusCode::UNAUTHORIZED),
        ] {
            let response = refused_by_guard((answer, "cause").into_response());
            assert_eq!(response.status(), expected);
            let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
            let passed_on = answer == expected && answer != StatusCode::UNAUTHORIZED;
            assert_eq!(body == "cause", passed_on, "{answer}");
        }
    }

    #[test]
    fn every_declared_route_has_exactly_one_authorization_policy() {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = vec![manifest.join("src/routes.rs")];
        let routes_dir = manifest.join("src/routes");
        files.extend(
            fs::read_dir(routes_dir)
                .expect("route directory")
                .map(|entry| entry.expect("route file").path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "rs")),
        );

        let mut declared = BTreeSet::new();
        for file in files {
            let source = fs::read_to_string(&file).expect("route source");
            declared.extend(extract_route_declarations(&source));
        }

        let configured = ROUTE_AUTHORIZATION
            .iter()
            .map(|rule| (rule.method.to_string(), rule.path.to_string()))
            .collect::<BTreeSet<_>>();

        assert_eq!(
            configured.len(),
            ROUTE_AUTHORIZATION.len(),
            "duplicate policy"
        );
        assert_eq!(declared, configured, "route authorization table drifted");
    }

    #[test]
    fn numeric_subjects_preserve_legacy_ids_and_bridge_string_ids() {
        assert_eq!(numeric_subject("42"), 42);
        assert!(subject_matches_numeric("42", 42));
        assert_eq!(
            numeric_subject("acct-string"),
            platform_auth::stable_numeric_subject_id("acct-string") as i64
        );
    }

    fn extract_route_declarations(source: &str) -> Vec<(String, String)> {
        let mut declarations = Vec::new();
        let mut remainder = source;
        while let Some(route_start) = remainder.find(".route(") {
            remainder = &remainder[route_start + ".route(".len()..];
            let Some(call_end) = matching_call_end(remainder) else {
                panic!("unclosed .route declaration");
            };
            let call = &remainder[..call_end];
            let path = first_string_literal(call).expect("route path literal");
            let method = ["get", "post", "put", "patch", "delete"]
                .into_iter()
                .find(|method| call.contains(&format!("{method}(")))
                .expect("route method");
            declarations.push((method.to_ascii_uppercase(), path));
            remainder = &remainder[call_end + 1..];
        }
        declarations
    }

    fn matching_call_end(source: &str) -> Option<usize> {
        let mut depth = 1usize;
        let mut in_string = false;
        let mut escaped = false;
        for (index, character) in source.char_indices() {
            if in_string {
                if escaped {
                    escaped = false;
                } else if character == '\\' {
                    escaped = true;
                } else if character == '"' {
                    in_string = false;
                }
                continue;
            }
            match character {
                '"' => in_string = true,
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(index);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn first_string_literal(source: &str) -> Option<String> {
        let start = source.find('"')? + 1;
        let tail = &source[start..];
        let end = tail.find('"')?;
        Some(tail[..end].to_string())
    }
}
