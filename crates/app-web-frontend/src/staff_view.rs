//! Staff who look at the game as a player sees it (ACT-011).
//!
//! The admin site opens `/staff-view#code=...&universe=...` in a new tab. The
//! page gives the code to the gateway once and gets a token, which goes into a
//! cookie of its own: whoever looks may be signed in as a player in the same
//! browser, and is that player again once the look has ended. While the cookie
//! is there, every page has the banner, and nothing but reading leaves this
//! site. What a look may read is decided by the gateway.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{ConnectInfo, Extension, Json, OriginalUri};
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE, COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::Router;
use platform_auth::{cookie_value, validate_token, Claims, FORWARDED_FOR_HEADER};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::i18n::{negotiate, Language, Locale};
use crate::layout::escape;
use crate::pages::errors::unavailable_page;
use crate::pages::public::render_public_page;
use crate::proxy::{
    mutation_origin_allowed, proxy_error, status_of, upstream_failure, REQUEST_TIMEOUT,
};
use crate::session::{add_cookies, client_address, cookie, replace_access_cookie};
use crate::AppState;

const COOKIE_NAME: &str = "universus_view";
/// Session ids of looks begin with this, and no others.
const SESSION_PREFIX: &str = "view.";
const PATH: &str = "/staff-view";
const ENDED: &str = "/staff-view?ended=1";

pub(crate) fn routes() -> Router {
    Router::new()
        .route(PATH, get(page))
        .route("/staff-view/open", post(open))
        .route("/staff-view/end", post(end))
}

/// The look behind a request. Its token is in place of the player's own.
#[derive(Clone)]
pub(crate) struct Look {
    claims: Claims,
}

fn token(headers: &HeaderMap) -> Option<&str> {
    let cookies = headers.get(COOKIE)?.to_str().ok()?;
    cookie_value(cookies, COOKIE_NAME).filter(|token| !token.is_empty())
}

fn look(state: &AppState, token: &str) -> Option<Look> {
    let claims = validate_token(&state.auth_config, token).ok()?;
    let is_look = claims
        .sid
        .as_deref()
        .is_some_and(|session| session.starts_with(SESSION_PREFIX));
    is_look.then_some(Look { claims })
}

fn without_cookie(state: &AppState, mut response: Response) -> Response {
    add_cookies(
        &mut response,
        [cookie(COOKIE_NAME, "", 0, state.secure_cookies)],
    );
    response
}

/// The look is over: a page says so, a script gets the answer of an ended session.
fn over(state: &AppState, path: &str) -> Response {
    let response = if path.starts_with("/game-api/") || path.starts_with("/api/") {
        proxy_error(StatusCode::UNAUTHORIZED, "The look has ended")
    } else {
        Redirect::to(ENDED).into_response()
    };
    without_cookie(state, response)
}

/// Around the whole site: puts the token of a look in place of the session.
pub(crate) async fn carry(
    state: Arc<AppState>,
    mut request: Request<Body>,
    next: Next<Body>,
) -> Response {
    let path = request.uri().path().to_string();
    // Among them what a worker keeps: it must not get the banner with a name.
    let elsewhere = [
        PATH, "/static/", "/assets/", "/health", "/ready", "/app/", "/sw.js",
    ];
    let expected = request.headers().get("x-view-mark");
    let wrong_view = || proxy_error(StatusCode::UNAUTHORIZED, "The look has ended");
    let Some(token) = token(request.headers()).map(str::to_string) else {
        if expected.is_some() {
            return wrong_view();
        }
        return next.run(request).await;
    };
    if elsewhere.iter().any(|start| path.starts_with(start)) {
        return next.run(request).await;
    }
    let Some(look) = look(&state, &token) else {
        return over(&state, &path);
    };
    if expected.is_some_and(|value| {
        value.as_bytes()
            != crate::session::mark(look.claims.sid.as_deref().unwrap_or_default()).as_bytes()
    }) {
        // Never follow a shared cookie into a different investigation.
        return wrong_view();
    }
    let reads = matches!(*request.method(), Method::GET | Method::HEAD);
    if (!reads && path != "/language") || path == "/ws" {
        let locale = negotiate(request.headers(), state.developer_pages);
        let body = json!({
            "success": false,
            "code": "read_only_view",
            "error": locale.text("shell.error.read_only_view"),
        });
        return (StatusCode::FORBIDDEN, Json(body)).into_response();
    }
    let locale = negotiate(request.headers(), state.developer_pages);
    replace_access_cookie(request.headers_mut(), Some(&token));
    request.extensions_mut().insert(look.clone());
    let mut response = next.run(request).await;
    // Nothing here starts or ends the session that this one stands before.
    response.headers_mut().remove(SET_COOKIE);
    // Public pages offer to install the site, which a look is not.
    let of_app = crate::install::head(&state, locale);
    with_banner(response, locale, &look, &of_app).await
}

/// In place of the check for a session, which a look is not.
pub(crate) async fn require_live(
    state: &AppState,
    mut request: Request<Body>,
    next: Next<Body>,
) -> Response {
    let Some(look) = request.extensions().get::<Look>().cloned() else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let path = request.uri().path().to_string();
    let token = crate::session::bearer_value(request.headers()).unwrap_or_default();
    let answer = state
        .http_client
        .get(format!("{}/api/auth/staff-view", state.api_gateway_url))
        .timeout(REQUEST_TIMEOUT)
        .bearer_auth(token)
        .send()
        .await;
    let unavailable = |cause: String| {
        tracing::error!(%cause, "checking a staff view failed");
        unavailable_page(
            negotiate(request.headers(), state.developer_pages),
            state.developer_pages,
        )
    };
    let answer = match answer {
        Ok(answer) if answer.status() == reqwest::StatusCode::UNAUTHORIZED => {
            return over(state, &path);
        }
        Ok(answer) if answer.status().is_success() => answer.json::<Value>().await,
        Ok(answer) => return unavailable(answer.status().to_string()),
        Err(error) => return unavailable(error.to_string()),
    };
    match answer {
        Ok(body) if body["data"]["active"] == true => {
            request.extensions_mut().insert(look.claims);
            next.run(request).await
        }
        Ok(_) => over(state, &path),
        Err(error) => unavailable(error.to_string()),
    }
}

/// Puts the banner on whatever page the site answers with, so that no page can
/// forget it.
/// The page with the banner, and without `leave_out`.
async fn with_banner(
    response: Response,
    locale: &'static Locale,
    look: &Look,
    leave_out: &str,
) -> Response {
    let is_page = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|kind| kind.starts_with("text/html"));
    if !is_page {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let html = match hyper::body::to_bytes(body).await {
        Ok(bytes) => String::from_utf8_lossy(&bytes).replacen(leave_out, "", 1),
        Err(error) => {
            tracing::error!(%error, "a page for a staff view cannot be read");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let Some(html) = add_banner(&html, locale, look) else {
        // Rather no page than one that hides whose game it is.
        tracing::error!("a page has no place for the banner of a staff view");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    parts.headers.remove(CONTENT_LENGTH);
    (parts, Html(html)).into_response()
}

fn add_banner(html: &str, locale: &'static Locale, look: &Look) -> Option<String> {
    let banner = locale
        .render(
            r#"<section class="staff-view-banner" aria-label="{{shell.staff_view.label}}">
  <p><strong>{{shell.staff_view.title}} <span dir="auto">@name</span></strong> <span>{{shell.staff_view.text}}</span> <span data-view-ends="@ends"></span></p>
  <form method="post" action="/staff-view/end"><button type="submit" class="compact-button">{{shell.staff_view.end}}</button></form>
</section>"#,
        )
        .replace("@ends", &look.claims.exp.to_string())
        .replace("@name", &escape(&look.claims.username));
    let (head, rest) = html.split_once("</head>")?;
    let at = rest.find("<body")?;
    let start = at + rest[at..].find('>')? + 1;
    Some(format!(
        "{head}<meta name=\"staff-view\" content=\"{}\"><meta name=\"view-mark\" content=\"{}\">\n</head>{}{banner}{}",
        look.claims.exp,
        crate::session::mark(look.claims.sid.as_deref().unwrap_or_default()),
        &rest[..start],
        &rest[start..]
    ))
}

/// Exchanges the code after `#`, or says that a look has ended.
async fn page(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
    OriginalUri(uri): OriginalUri,
) -> Html<String> {
    let body = if uri.query() == Some("ended=1") {
        r#"<p class="lead">{{shell.staff_view.ended}}</p><p role="status" data-view-ended>{{shell.staff_view.close_tab}}</p>"#
    } else {
        r#"<form class="auth-form" data-auth-form="staff-view" method="post" novalidate><p class="form-feedback" role="status"></p></form>"#
    };
    Html(render_public_page(&state, locale, PATH, body))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OpenBody {
    code: String,
    universe_id: i64,
}

async fn open(
    Extension(state): Extension<Arc<AppState>>,
    peer: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Json(body): Json<OpenBody>,
) -> Response {
    if !mutation_origin_allowed(&Method::POST, &headers, state.secure_cookies) {
        return proxy_error(StatusCode::FORBIDDEN, "Open the link from the admin site");
    }
    let mut request = state
        .http_client
        .post(format!(
            "{}/api/auth/staff-view/open",
            state.api_gateway_url
        ))
        .timeout(REQUEST_TIMEOUT)
        .json(&json!({ "code": body.code, "universeId": body.universe_id }));
    if let Some(client) = client_address(&state, peer.as_ref(), &headers).await {
        request = request.header(FORWARDED_FOR_HEADER, client.to_string());
    }
    let answer = match request.send().await {
        Ok(answer) => answer,
        Err(error) => {
            tracing::warn!(%error, "a staff view could not be opened");
            return upstream_failure(&error);
        }
    };
    let status = status_of(&answer);
    let answer = match answer.json::<Value>().await {
        Ok(answer) => answer,
        Err(error) => {
            tracing::warn!(%error, "a staff view could not be opened");
            return upstream_failure(&error);
        }
    };
    if !status.is_success() {
        return (status, Json(answer)).into_response();
    }
    let issued = answer["data"]["accessToken"]
        .as_str()
        .and_then(|token| Some((token, look(&state, token)?)));
    let Some((token, look)) = issued else {
        tracing::error!("the API gateway issued no token for a staff view");
        return proxy_error(StatusCode::BAD_GATEWAY, "The view cannot be opened now");
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let mut response = StatusCode::NO_CONTENT.into_response();
    let lasts = (look.claims.exp - now).max(0);
    add_cookies(
        &mut response,
        [cookie(COOKIE_NAME, token, lasts, state.secure_cookies)],
    );
    response
}

/// The button in the banner. It works without scripts.
async fn end(
    Extension(state): Extension<Arc<AppState>>,
    peer: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if !mutation_origin_allowed(&Method::POST, &headers, state.secure_cookies) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(token) = token(&headers) else {
        return Redirect::to(ENDED).into_response();
    };
    let mut request = state
        .http_client
        .post(format!("{}/api/auth/staff-view/end", state.api_gateway_url))
        .timeout(REQUEST_TIMEOUT)
        // Not as a session: that one changes nothing.
        .json(&json!({ "token": token }));
    if let Some(client) = client_address(&state, peer.as_ref(), &headers).await {
        request = request.header(FORWARDED_FOR_HEADER, client.to_string());
    }
    let cause = match request.send().await {
        // Unauthorized: it was over already.
        Ok(answer)
            if answer.status().is_success()
                || answer.status() == reqwest::StatusCode::UNAUTHORIZED =>
        {
            return without_cookie(&state, Redirect::to(ENDED).into_response());
        }
        Ok(answer) => answer.status().to_string(),
        Err(error) => error.to_string(),
    };
    // The cookie stays, so that the banner and its button do too.
    tracing::error!(%cause, "a staff view could not be ended");
    unavailable_page(
        negotiate(&headers, state.developer_pages),
        state.developer_pages,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use axum::http::header::{HOST, LOCATION, ORIGIN};
    use axum::http::HeaderValue;
    use tower::ServiceExt;

    fn view_token() -> String {
        platform_auth::generate_session_token_with_email(
            &test_state().auth_config,
            "7",
            "<Ada>",
            None,
            "player",
            Some(1),
            "view.0123456789abcdef0123456789abcdef",
            0,
        )
        .unwrap()
    }

    async fn ask(method: Method, path: &str, token: &str) -> Response {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(HOST, "universus.test")
            .header(ORIGIN, "http://universus.test")
            .header(COOKIE, format!("{COOKIE_NAME}={token}"))
            .body(Body::empty())
            .unwrap();
        test_router().oneshot(request).await.unwrap()
    }

    #[tokio::test]
    async fn stale_tabs_cannot_follow_a_replaced_or_missing_view_cookie() {
        for token in [view_token(), String::new()] {
            let request = Request::builder()
                .uri("/game-api/api/auth/staff-view")
                .header(HOST, "universus.test")
                .header("x-view-mark", "previous")
                .header(COOKIE, format!("{COOKIE_NAME}={token}"))
                .body(Body::empty())
                .unwrap();
            let response = test_router().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            assert!(!response.headers().contains_key(SET_COOKIE));
        }
    }

    #[tokio::test]
    async fn every_page_of_a_look_has_the_banner() {
        for path in ["/", "/terms", "/nowhere"] {
            let response = ask(Method::GET, path, &view_token()).await;
            let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
            let html = String::from_utf8(body.to_vec()).unwrap();
            assert!(html.contains("staff-view-banner"), "{path}: {html}");
            assert!(html.contains("&lt;Ada&gt;") && !html.contains("<Ada>"));
            assert!(html.contains(r#"<meta name="staff-view""#), "{path}");
            // No app for staff, and no worker.
            assert!(!html.contains(r#"rel="manifest""#), "{path}");
            assert!(!html.contains(r#"name="service-worker""#), "{path}");
        }
    }

    #[tokio::test]
    async fn only_the_ended_page_offers_to_close_the_view_tab() {
        for (path, ended) in [(PATH, false), (ENDED, true)] {
            let response = ask(Method::GET, path, "").await;
            let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
            let html = String::from_utf8(body.to_vec()).unwrap();
            assert_eq!(html.contains("data-view-ended"), ended);
            assert_eq!(html.contains(r#"data-auth-form="staff-view""#), !ended);
            assert!(!html.contains("{{shell.staff_view."));
        }
    }

    #[tokio::test]
    async fn a_look_changes_nothing() {
        for (method, path) in [
            (Method::POST, "/game-api/api/fleet"),
            (Method::POST, "/game-api/api/auth/logout"),
            (Method::DELETE, "/game-api/api/auth/staff-view"),
            (Method::GET, "/ws"),
        ] {
            let response = ask(method, path, &view_token()).await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
            assert!(response.headers().get(SET_COOKIE).is_none(), "{path}");
        }
    }

    #[tokio::test]
    async fn a_look_that_is_over_loses_its_cookie() {
        for token in ["x", &user_token()] {
            let page = ask(Method::GET, "/overview", token).await;
            assert_eq!(page.status(), StatusCode::SEE_OTHER);
            assert_eq!(page.headers()[LOCATION], ENDED);
            let cookie = page.headers()[SET_COOKIE].to_str().unwrap();
            assert!(cookie.starts_with("universus_view=;") && cookie.contains("Max-Age=0"));
            let call = ask(Method::GET, "/game-api/api/planets", token).await;
            assert_eq!(call.status(), StatusCode::UNAUTHORIZED);
        }
    }

    #[test]
    fn a_page_without_a_body_is_not_shown() {
        let look = look(&test_state(), &view_token()).unwrap();
        assert!(add_banner("<p>x</p>", crate::i18n::default_locale(), &look).is_none());
        assert!(token(&HeaderMap::new()).is_none());
        let value = HeaderValue::from_static("a=b; universus_view=t");
        let headers = HeaderMap::from_iter([(COOKIE, value)]);
        assert_eq!(token(&headers), Some("t"));
    }
}
