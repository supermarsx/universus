//! The API under the secret address. Pages call `api/...` there; the session
//! goes along from the cookie, and tokens never reach the browser's scripts.

use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::header::{
    ACCEPT, CONTENT_DISPOSITION, CONTENT_TYPE, RETRY_AFTER, SET_COOKIE, USER_AGENT,
};
use axum::http::{HeaderName, HeaderValue, Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Json, RequestExt};
use platform_auth::{
    validate_token, ACCESS_TOKEN_HEADER, FORWARDED_FOR_HEADER, SEEN_REVISION_HEADER,
    STAFF_SITE_HEADER,
};
use platform_observability::http::{request_id, REQUEST_ID_HEADER};
use serde_json::{json, Value};

use crate::session::{cookie, expired_cookie, token};
use crate::site::{Inner, Visit};

/// The browser waits a little longer, so that it gets this answer.
/// Which universe, or which shard, a request of staff is about.
const UNIVERSE_HEADER: &str = "x-universus-universe";
const SHARD_HEADER: &str = "x-universus-shard";
const TIMEOUT: Duration = Duration::from_secs(20);
const LOGIN: &str = "/api/auth/login";
const LOGOUT: &str = "/api/auth/logout";
const LOGIN_COOKIE: &str = "universus_staff_challenge";

/// What the admin site needs of the account functions. The rest belongs to the
/// player site: changing a password, for example, starts a player session.
const ACCOUNT_ROUTES: &[(Method, &str)] = &[
    (Method::POST, LOGIN),
    (Method::POST, LOGOUT),
    (Method::POST, "/api/auth/step-up"),
    (Method::GET, "/api/auth/passkeys"),
    (Method::POST, "/api/auth/passkeys/register/options"),
    (Method::POST, "/api/auth/passkeys/register/finish"),
    (Method::POST, "/api/auth/passkeys/remove"),
    (Method::GET, "/api/auth/sessions"),
    (Method::GET, "/api/auth/second-factor"),
    (Method::POST, "/api/auth/second-factor/enrolment"),
    (Method::POST, "/api/auth/second-factor/confirmation"),
    (Method::POST, "/api/auth/second-factor/recovery-codes"),
];

fn is_open(method: &Method, path: &str) -> bool {
    if !path.starts_with("/api/auth/") {
        return true;
    }
    let one_session = path
        .strip_prefix("/api/auth/sessions/")
        .is_some_and(|id| !id.is_empty() && !id.contains('/'));
    (*method == Method::DELETE && one_session)
        || ACCOUNT_ROUTES
            .iter()
            .any(|(allowed, route)| allowed == method && *route == path)
}

pub(crate) async fn forward(
    site: &Inner,
    visit: &Visit,
    path: &str,
    request: Request<Body>,
) -> Response {
    if !matches!(
        visit.method,
        Method::GET | Method::HEAD | Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    ) {
        return refused(StatusCode::METHOD_NOT_ALLOWED, "request_refused");
    }
    if !is_open(&visit.method, path) {
        return refused(StatusCode::NOT_FOUND, "not_found");
    }
    let https = site.config.site_url.https();
    let session = token(&visit.headers).filter(|token| {
        // Also refuses the token of a player that was put into this cookie.
        validate_token(&site.config.auth, token).is_ok()
    });
    if session.is_none() && path != LOGIN {
        let mut response = refused(StatusCode::UNAUTHORIZED, "unauthorized");
        if path == LOGOUT {
            set_cookie(&mut response, expired_cookie(&visit.base, https));
        }
        return response;
    }
    let host = if path.starts_with("/api/admin/") {
        &site.config.admin_api_url
    } else {
        &site.config.gateway_url
    };
    let Some(url) = upstream_url(host, path, request.uri().query()) else {
        return refused(StatusCode::BAD_REQUEST, "request_refused");
    };
    let Ok(body) = request.extract::<Bytes, _>().await else {
        return refused(StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large");
    };

    let method = reqwest::Method::from_bytes(visit.method.as_str().as_bytes())
        .expect("one of the methods above");
    let mut upstream = site.client.request(method, url).timeout(TIMEOUT);
    // Chosen by the server that accepted the request. Do not copy any
    // browser-supplied mode, host or origin into a WebAuthn ceremony.
    if site.config.shared_port
        && (matches!(path, LOGIN | "/api/auth/step-up") || path.starts_with("/api/auth/passkeys"))
    {
        upstream = upstream.header(platform_auth::SHARED_STAFF_HEADER, "1");
    }
    // The device names itself in the list of sessions.
    for name in [ACCEPT, CONTENT_TYPE, USER_AGENT] {
        if let Some(value) = visit.headers.get(&name) {
            upstream = upstream.header(name.as_str(), value.as_bytes());
        }
    }
    if let Some(id) = request_id() {
        upstream = upstream.header(REQUEST_ID_HEADER, id);
    }
    for name in [SEEN_REVISION_HEADER, UNIVERSE_HEADER, SHARD_HEADER] {
        if let Some(value) = visit.headers.get(name) {
            upstream = upstream.header(name, value.as_bytes());
        }
    }
    if let Some(address) = &visit.client_address {
        upstream = upstream.header(FORWARDED_FOR_HEADER, address);
    }
    // Bind pre-session challenges to this browser. Never forward a browser's
    // choice of upstream header or expose the binding to page scripts.
    let mut challenge = None;
    if path == LOGIN {
        let binding = visit
            .headers
            .get_all(axum::http::header::COOKIE)
            .iter()
            .filter_map(|line| line.to_str().ok())
            .find_map(|line| platform_auth::cookie_value(line, LOGIN_COOKIE))
            .filter(|value| {
                value.len() == 43
                    && value
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            })
            .map(str::to_owned)
            .unwrap_or_else(platform_auth::generate_secure_id);
        upstream = upstream
            .header(STAFF_SITE_HEADER, "1")
            .header("x-staff-login-binding", &binding);
        challenge = Some(binding);
    } else if let Some(session) = session {
        upstream = upstream.bearer_auth(session);
    }
    if !body.is_empty() {
        upstream = upstream.body(body);
    }

    let answer = async {
        let response = upstream.send().await?;
        // The HTTP client is on a newer http crate than the server.
        let status =
            StatusCode::from_u16(response.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
        let headers = response.headers().clone();
        Ok::<_, reqwest::Error>((status, headers, response.bytes().await?))
    };
    let (status, headers, bytes) = match answer.await {
        Ok(answer) => answer,
        Err(error) => {
            let timed_out = error.is_timeout() && !error.is_connect();
            tracing::warn!(error = %error.without_url(), "a request of the admin site got no answer");
            let mut response = if timed_out {
                refused(StatusCode::GATEWAY_TIMEOUT, "gateway_timeout")
            } else {
                refused(StatusCode::BAD_GATEWAY, "gateway_unavailable")
            };
            if path == LOGOUT {
                set_cookie(&mut response, expired_cookie(&visit.base, https));
            }
            return response;
        }
    };

    let bytes = if status.is_success() {
        bytes.to_vec()
    } else {
        with_code(&bytes)
    };
    // Only a pending second factor needs a browser binding. A refusal
    // such as not_staff must not leave a login cookie.
    let challenge = challenge.filter(|_| {
        status == StatusCode::FORBIDDEN
            && serde_json::from_slice::<Value>(&bytes)
                .ok()
                .is_some_and(|body| {
                    matches!(
                        body["code"].as_str(),
                        Some("second_factor_required" | "email_login_sent")
                    )
                })
    });
    let mut response = (status, bytes).into_response();
    response.headers_mut().remove(CONTENT_TYPE);
    for name in [
        CONTENT_TYPE,
        CONTENT_DISPOSITION,
        RETRY_AFTER,
        // Where the next part of a long export starts.
        HeaderName::from_static("x-next-before-id"),
    ] {
        if let Some(value) = headers
            .get(name.as_str())
            .and_then(|value| HeaderValue::from_bytes(value.as_bytes()).ok())
        {
            response.headers_mut().insert(name, value);
        }
    }
    if let Some(binding) = challenge {
        let secure = if https { "; Secure" } else { "" };
        let mut value = HeaderValue::from_str(&format!(
            "{LOGIN_COOKIE}={binding}; Path={}; HttpOnly; SameSite=Strict; Max-Age=600{secure}",
            visit.base
        ))
        .ok();
        if let Some(cookie) = &mut value {
            cookie.set_sensitive(true);
        }
        set_cookie(&mut response, value);
    }
    if path == LOGIN && status.is_success() {
        let issued = headers
            .get(ACCESS_TOKEN_HEADER)
            .and_then(|value| value.to_str().ok())
            .filter(|token| validate_token(&site.config.auth, token).is_ok())
            .and_then(|token| cookie(&visit.base, token, https));
        if issued.is_none() {
            tracing::error!("the API gateway issued no token for the admin site");
            return refused(StatusCode::BAD_GATEWAY, "gateway_unavailable");
        }
        set_cookie(&mut response, issued);
        let secure = if https { "; Secure" } else { "" };
        set_cookie(
            &mut response,
            HeaderValue::from_str(&format!(
                "{LOGIN_COOKIE}=; Path={}; HttpOnly; SameSite=Strict; Max-Age=0{secure}",
                visit.base
            ))
            .ok(),
        );
    }
    if path == LOGOUT {
        set_cookie(&mut response, expired_cookie(&visit.base, https));
    }
    response
}

fn set_cookie(response: &mut Response, cookie: Option<HeaderValue>) {
    if let Some(cookie) = cookie {
        response.headers_mut().append(SET_COOKIE, cookie);
    }
}

/// `None` if the address would lead anywhere but to `path`, for example with
/// `..` or an encoded slash.
fn upstream_url(host: &str, path: &str, query: Option<&str>) -> Option<reqwest::Url> {
    let lower = path.to_ascii_lowercase();
    if ["%2f", "%5c", "%2e", "\\", "//"]
        .iter()
        .any(|trick| lower.contains(trick))
    {
        return None;
    }
    let mut url = reqwest::Url::parse(&format!("{host}{path}")).ok()?;
    if !url.path().ends_with(path) {
        return None;
    }
    url.set_query(query);
    Some(url)
}

/// The admin API names its errors in `error`, the gateway in `code`. Pages find
/// the name in `code` either way.
fn with_code(bytes: &[u8]) -> Vec<u8> {
    match serde_json::from_slice::<Value>(bytes) {
        Ok(Value::Object(mut body)) if !body.contains_key("code") => {
            let Some(Value::String(name)) = body.get("error").cloned() else {
                return bytes.to_vec();
            };
            let is_name = name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
            if is_name {
                body.insert("code".to_string(), Value::String(name));
                body.remove("error");
            }
            Value::Object(body).to_string().into_bytes()
        }
        _ => bytes.to_vec(),
    }
}

fn refused(status: StatusCode, code: &str) -> Response {
    (status, Json(json!({ "success": false, "code": code }))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_functions_of_the_player_site_are_closed() {
        for (method, path) in [
            (Method::POST, "/api/auth/login"),
            (Method::GET, "/api/auth/passkeys"),
            (Method::POST, "/api/auth/passkeys/register/options"),
            (Method::POST, "/api/auth/passkeys/register/finish"),
            (Method::POST, "/api/auth/passkeys/remove"),
            (Method::DELETE, "/api/auth/sessions/abc"),
            (Method::GET, "/api/admin/dashboard"),
            (Method::GET, "/api/config/parameters"),
        ] {
            assert!(is_open(&method, path), "{path}");
        }
        for (method, path) in [
            (Method::GET, "/api/auth/login"),
            (Method::GET, "/api/auth/passkeys/register/options"),
            (Method::POST, "/api/auth/passkeys"),
            (Method::POST, "/api/auth/register"),
            (Method::POST, "/api/auth/refresh"),
            (Method::POST, "/api/auth/password/change"),
            (Method::POST, "/api/auth/second-factor/removal"),
            (Method::DELETE, "/api/auth/sessions/a/b"),
        ] {
            assert!(!is_open(&method, path), "{path}");
        }
    }

    #[test]
    fn an_address_cannot_leave_its_path() {
        let url = |path| upstream_url("http://api:1", path, Some("a=/../b"));
        assert_eq!(
            url("/api/admin/x").unwrap().as_str(),
            "http://api:1/api/admin/x?a=/../b"
        );
        for path in [
            "/api/admin/../auth/x",
            "/api/admin/%2e%2e/x",
            "/api/admin/%2E./x",
            "/api/admin%2fx",
            "/api/x\\y",
            "/api//x",
            "/api/x?y",
            "/api/x#y",
        ] {
            assert!(url(path).is_none(), "{path}");
        }
    }

    #[test]
    fn errors_get_a_code() {
        let code = |body: Value| {
            serde_json::from_slice::<Value>(&with_code(body.to_string().as_bytes())).unwrap()
                ["code"]
                .clone()
        };
        assert_eq!(
            code(json!({"status": "error", "error": "step_up_required"})),
            "step_up_required"
        );
        assert_eq!(code(json!({"code": "a", "error": "b_c"})), "a");
        assert_eq!(code(json!({"error": "Some text."})), Value::Null);
        assert_eq!(with_code(b"not json"), b"not json");
    }
}
