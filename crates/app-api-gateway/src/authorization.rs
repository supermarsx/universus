use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::{ConnectInfo, MatchedPath};
use axum::http::{header, HeaderValue, Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::RequestExt;
use platform_auth::{LiveSession, SessionLookup};
use platform_db::{StaffActor, StaffError};

use crate::accounts::AccountRepository;
use crate::auth_guard::{refusal, shard_accounts, BearerToken, RefusalCode};
use crate::response::{refused, service_unavailable, Rejection};
use crate::routes::staff_view::{is_view, view_refusal, STAFF_ADMISSION_PATH, VIEW_HEADER};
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
        // Nobody has to sign in here, but a staff view changes nothing here either.
        if method != "GET" && carries_view(&request) {
            return view_refusal(request.method(), None)
                .unwrap_or_else(|| authorization_response(StatusCode::FORBIDDEN, "Forbidden"));
        }
        return next.run(request).await;
    }

    let staff_route = matches!(
        rule.policy,
        ActorPolicy::Admin | ActorPolicy::SuperAdmin | ActorPolicy::AdminOrService { .. }
    );
    if let Err(refusal) = request.extract_parts::<BearerToken>().await {
        if staff_route && refusal.status() == StatusCode::FORBIDDEN {
            let code = refusal
                .extensions()
                .get::<RefusalCode>()
                .map_or("permission_denied", |code| code.0);
            let refused = RefusedStaffRequest::of(&request, &matched_path, token_claims(&request));
            if let Some(refused) = refused {
                refused.note_after_guard(code).await;
            }
        }
        return refused_by_guard(refusal);
    }

    let Some(claims) = request.extensions().get::<platform_auth::Claims>() else {
        return authorization_response(StatusCode::UNAUTHORIZED, "Unauthorized");
    };
    let refused_staff = || {
        staff_route
            .then(|| RefusedStaffRequest::of(&request, &matched_path, Some(claims.clone())))
            .flatten()
    };
    let Some(role) = ActorRole::from_claim(&claims.role) else {
        if let Some(refused) = refused_staff() {
            refused.note("permission_denied").await;
        }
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
        // Player routes stay out of the staff log: an account there is nobody's
        // colleague, and somebody else's planet is no staff function.
        if let Some(refused) = refused_staff() {
            refused.note("permission_denied").await;
        }
        return authorization_response(StatusCode::FORBIDDEN, "Forbidden");
    }
    let is_view = is_view(claims);
    // A session of the admin site does not play, so whoever gets hold of its
    // cookie cannot do anything as the player.
    let from_staff_site = request
        .extensions()
        .get::<LiveSession>()
        .is_some_and(|session| session.staff_site);
    if from_staff_site && !staff_route && !matched_path.starts_with("/api/auth/") {
        return refusal(
            StatusCode::FORBIDDEN,
            "staff_session",
            "This session belongs to the admin site.",
        );
    }
    let reads = matches!(*request.method(), Method::GET | Method::HEAD);
    let route = format!("{} {}", request.method(), request.uri().path());
    let keeps_record = matched_path.starts_with(STAFF_ADMISSION_PATH);
    let mut change = None;
    if staff_route && !reads && !keeps_record && claims.is_access_token() {
        let extensions = request.extensions();
        let Some(accounts) = extensions.get::<AccountRepository>() else {
            return service_unavailable("Staff changes are unavailable");
        };
        let template = format!("{} {matched_path}", request.method());
        let address = client_address(&request);
        match admit_staff_change(accounts, claims, address, &template, &route).await {
            Ok(entry) => {
                change = entry.map(|entry| (accounts.clone(), claims.clone(), entry));
            }
            Err(refused) => return refused.into_response(),
        }
    }

    if !is_view {
        let response = next.run(request).await;
        if let Some((accounts, claims, entry)) = change {
            let status = response.status().as_u16();
            if let Err(cause) = record_outcome(&accounts, &claims, entry, "", status).await {
                // The change itself is over. The log shows it as unclear.
                tracing::error!(%cause, route, status, "the outcome of a staff change was not recorded");
            }
        }
        return response;
    }
    let mut response = platform_db::looking_only(next.run(request)).await;
    response
        .headers_mut()
        .insert(VIEW_HEADER, HeaderValue::from_static("read-only"));
    response
}

fn client_address(request: &Request<Body>) -> Option<String> {
    request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|peer| peer.0.ip().to_string())
}

/// A staff request on its way to the record of refusals (ADM-014). The caller
/// is refused in every case.
struct RefusedStaffRequest {
    accounts: AccountRepository,
    claims: platform_auth::Claims,
    address: Option<String>,
    template: String,
    path: String,
}

impl RefusedStaffRequest {
    fn of(
        request: &Request<Body>,
        template: &str,
        claims: Option<platform_auth::Claims>,
    ) -> Option<Self> {
        let method = request.method();
        Some(Self {
            accounts: request.extensions().get::<AccountRepository>()?.clone(),
            claims: claims?,
            address: client_address(request),
            template: format!("{method} {template}"),
            path: format!("{method} {}", request.uri().path()),
        })
    }

    async fn note(self, code: &str) {
        // Accounts in memory exist in tests only, without a log.
        if let Ok(database) = self.accounts.durable() {
            database
                .note_refused_caller(&self.claims, self.address, &self.template, &self.path, code)
                .await;
        }
    }

    /// The guard refused a live session, and then nothing has looked for the
    /// shard of the account yet.
    async fn note_after_guard(mut self, code: &str) {
        match shard_accounts(&self.accounts, &self.claims).await {
            Ok(Some(accounts)) => {
                self.accounts = accounts;
                self.note(code).await;
            }
            Ok(None) => {}
            Err(cause) => {
                tracing::error!(%cause, route = self.template, "a refused staff request was not recorded");
            }
        }
    }
}

fn token_claims(request: &Request<Body>) -> Option<platform_auth::Claims> {
    let token = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(platform_auth::extract_bearer_token)?;
    platform_auth::validate_token(&platform_auth::AuthConfig::from_env(), token).ok()
}

fn carries_view(request: &Request<Body>) -> bool {
    token_claims(request).is_some_and(|claims| is_view(&claims))
}

/// A change by staff needs a sign-in proof of the last minutes and is put on
/// record before it begins (ADM-009, ADM-014), here as in the admin API. Returns
/// the entry, for its outcome.
pub(crate) async fn admit_staff_change(
    accounts: &AccountRepository,
    claims: &platform_auth::Claims,
    address: Option<String>,
    template: &str,
    route: &str,
) -> Result<Option<i64>, Rejection> {
    let unavailable = || service_unavailable("Staff changes are unavailable");
    let database = match accounts.durable() {
        Ok(database) => database,
        // Accounts in memory exist in tests only, without staff.
        Err(_) if accounts.accepts_sessionless_tokens() => return Ok(None),
        Err(_) => return Err(unavailable().into()),
    };
    let (Ok(user_id), Some(session_id)) = (claims.sub.parse::<i32>(), claims.sid.as_deref()) else {
        return Err(authorization_response(StatusCode::FORBIDDEN, "Forbidden").into());
    };
    let actor = StaffActor::session(user_id, session_id, address);
    database
        .admit_staff_request(&actor, template, route)
        .await
        .map(Some)
        .map_err(|refused| {
            if refused.status() == 503 {
                tracing::error!(cause = %refused, route, "a staff change was not admitted");
                return unavailable().into();
            }
            let message = match refused {
                StaffError::StepUpRequired => "Confirm your password and second factor first",
                _ => "This is not allowed now",
            };
            refusal(StatusCode::FORBIDDEN, refused.code(), message).into()
        })
}

/// Adds to an admitted change how it was answered. `service` is what its route
/// begins with, empty for the gateway's own.
pub(crate) async fn record_outcome(
    accounts: &AccountRepository,
    claims: &platform_auth::Claims,
    entry: i64,
    service: &str,
    status: u16,
) -> Result<(), String> {
    let database = accounts.durable().map_err(|cause| format!("{cause:?}"))?;
    let user_id = claims.sub.parse().map_err(|_| "no account")?;
    database
        .record_staff_outcome(user_id, entry, service, status)
        .await
        .map_err(|cause| cause.to_string())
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

/// The number of the signed account, 0 if it has none.
pub(crate) fn own_numeric_id(subject: &str) -> i64 {
    numeric_subject(subject)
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
    refused(status, error)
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

    #[test]
    fn chained_route_methods_each_require_their_own_policy() {
        let routes = extract_route_declarations(
            r#".route("/settings", get(read_settings).post(save_settings))"#,
        );
        assert_eq!(
            routes,
            [
                ("GET".to_owned(), "/settings".to_owned()),
                ("POST".to_owned(), "/settings".to_owned()),
            ]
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
            let before = declarations.len();
            for method in ["get", "post", "put", "patch", "delete"] {
                if call.contains(&format!("{method}(")) {
                    declarations.push((method.to_ascii_uppercase(), path.clone()));
                }
            }
            assert!(
                declarations.len() > before,
                "missing route method for {path}"
            );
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
