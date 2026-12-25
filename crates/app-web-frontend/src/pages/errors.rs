//! Error pages and the notice shown where a feature is missing.

use std::sync::Arc;

use axum::extract::{Extension, OriginalUri};
use axum::http::{header::RETRY_AFTER, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};

use crate::i18n::{Language, Locale};
use crate::layout::{brand, escape, foot_line, language_menu, Document};
use crate::{session, AppState};
use platform_auth::{SessionRejection, SessionRequirement};

pub(crate) async fn not_found_page(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
    OriginalUri(uri): OriginalUri,
) -> (StatusCode, Html<String>) {
    let message = locale.format("errors.not_found.text", &[("path", uri.path())]);
    (
        StatusCode::NOT_FOUND,
        Html(render_error_page(
            locale,
            state.developer_pages,
            "404",
            locale.text("errors.not_found.title"),
            &escape(&message),
        )),
    )
}

/// Any address that leads nowhere. Whoever has a session waits for its check, as
/// on the admin pages: answering 404 only here would tell that those exist.
pub(crate) async fn unknown_page(
    state: Extension<Arc<AppState>>,
    language: Language,
    uri: OriginalUri,
    headers: HeaderMap,
) -> Response {
    if let Err(rejection @ SessionRejection::Unavailable(_)) =
        session::authenticate(&state, &headers, SessionRequirement::default()).await
    {
        return unchecked_page(&rejection, language.0, state.developer_pages);
    }
    not_found_page(state, language, uri).await.into_response()
}

/// The session was not checked: because the player made too many requests, or
/// because of an outage.
pub(crate) fn unchecked_page(
    rejection: &SessionRejection,
    locale: &'static Locale,
    developer: bool,
) -> Response {
    let Some(wait) = rejection.retry_after() else {
        if let SessionRejection::Unavailable(error) = rejection {
            tracing::error!(%error, "session check failed");
        }
        return unavailable_page(locale, developer);
    };
    // `start.js` loads the page again after that time (UIX-036). An empty
    // address is that of this page.
    let message = format!(
        r#"<span role="status" data-again="{wait}">{text}</span></p>
  <p><a class="button" href="">{retry}</a>"#,
        text = escape(locale.text("shell.error.too_many")),
        retry = escape(locale.text("shell.view.retry")),
    );
    (
        StatusCode::TOO_MANY_REQUESTS,
        [(RETRY_AFTER, wait.to_string())],
        Html(render_error_page(
            locale,
            developer,
            "429",
            locale.text("shell.view.failed"),
            &message,
        )),
    )
        .into_response()
}

/// The session cannot be checked at the moment.
pub(crate) fn unavailable_page(locale: &'static Locale, developer: bool) -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Html(render_error_page(
            locale,
            developer,
            "503",
            locale.text("errors.unavailable.title"),
            &escape(locale.text("errors.unavailable.text")),
        )),
    )
        .into_response()
}

/// A form without a script could not be carried out at the moment.
pub(crate) fn busy_page(locale: &'static Locale, developer: bool) -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Html(render_error_page(
            locale,
            developer,
            "503",
            locale.text("shell.view.failed"),
            &escape(locale.text("shell.error.gateway_unavailable")),
        )),
    )
        .into_response()
}

/// `title` is text, `message` is HTML. The page refers to no address but `/`.
pub(crate) fn render_error_page(
    locale: &'static Locale,
    developer: bool,
    code: &str,
    title: &str,
    message: &str,
) -> String {
    let body = format!(
        r#"<header class="public-header">{brand}{languages}</header>
<main id="content" class="error-page">
  <p class="error-code" aria-hidden="true">{code}</p>
  <h1>{title}</h1>
  <p>{message}</p>
  <p><a class="button secondary" href="/">{home}</a></p>
</main>
{footer}"#,
        brand = brand("/"),
        code = escape(code),
        title = escape(title),
        home = escape(locale.text("errors.home")),
        languages = language_menu(locale, "/", developer),
        footer = foot_line(locale, "/", ""),
    );
    Document {
        locale,
        title,
        meta: "",
        attributes: r#"class="public""#,
        body: &body,
        script: "public.js",
    }
    .render()
}

/// A page whose feature the API does not offer yet.
pub(crate) fn contract_gap(title: &str, message: &str, href: &str, action: &str) -> String {
    format!(
        r#"<section class="notice-card contract-gap" role="note"><span class="eyebrow">{{{{errors.not_built}}}}</span><h2>{title}</h2><p>{message}</p><a class="button secondary" href="{href}">{action}</a></section>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n;
    use crate::pages::page_body_for;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    #[tokio::test]
    async fn unknown_routes_are_404_and_name_the_path_escaped() {
        for path in ["/this-does-not-exist", "/404", "/x&y'z"] {
            let response = test_router()
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
            let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
            let html = String::from_utf8_lossy(&body);
            assert!(html.contains("404"));
            assert!(html.contains(&escape(path)), "{path}");
        }
    }

    #[test]
    fn render_error_page_contains_message() {
        let html = render_error_page(
            i18n::default_locale(),
            false,
            "418",
            "Test <Error>",
            "Something <b>went</b> wrong",
        );
        assert!(html.contains("Test &lt;Error&gt;"));
        assert!(html.contains("Something <b>went</b> wrong"));
        assert!(html.contains(r#"href="/""#));
    }

    #[test]
    fn page_body_for_unknown() {
        let body = page_body_for("Something Random");
        assert!(body.contains("Something Random"));
        assert!(body.contains("contract-gap"));
        assert!(!body.contains("Content for"));
    }
}
