//! Pages anyone can open: landing, sign-in, registration, account recovery and
//! the pages behind links in emails.
//!
//! Links in emails carry their token after `#`, for example
//! `/reset-password#token=...`. Browsers do not send that part, so the token
//! reaches neither logs nor other sites.

use axum::extract::{Extension, OriginalUri, Query};
use axum::http::Uri;
use axum::response::{Html, IntoResponse, Redirect, Response};
use serde::Deserialize;
use std::sync::Arc;

use super::{AccessLevel, RouteEntry};
use crate::i18n::{Language, Locale};
use crate::layout::{
    back_button, brand, escape, foot_line, icon, install_line, language_menu, Document,
};
use crate::static_files::url;
use crate::AppState;

const fn public(path: &'static str, title: &'static str) -> RouteEntry {
    RouteEntry {
        path,
        title,
        access: AccessLevel::Public,
        nav_section: None,
        nav_order: 0,
    }
}

pub(crate) const ROUTES: &[RouteEntry] = &[
    public("/", "Home"),
    public("/index.html", "Home"),
    public("/login", "Login"),
    public("/register", "Register"),
    public("/forgot-password", "Forgot Password"),
    public("/reset-password", "Reset Password"),
    public("/verify-email", "Verify Email"),
    public("/confirm-email", "Confirm Email"),
    public("/undo-email", "Undo Email Change"),
    public("/oauth/register", "Register With Provider"),
    public("/oauth/second-factor", "Second Factor"),
    public("/conditions", "Conditions"),
    public("/appeal", "Appeal"),
    // Public on purpose: staff have no session on the player site before the
    // code after `#` is traded for one. Its handler is in `staff_view.rs`.
    public("/staff-view", "Staff View"),
    public("/terms", "Terms"),
    public("/privacy-policy", "Privacy Policy"),
    public("/status", "Status"),
];

/// Public pages have their own handlers.
pub(crate) fn body_for(_title: &str) -> Option<String> {
    None
}

/// A labelled input with room for a hint and an error, which `fieldError` in
/// `components.js` fills. The result is a template for [`Locale::render`].
fn field(id: &str, label: &str, attributes: &str, hint: Option<&str>) -> String {
    let (describes, hint) = match hint {
        Some(key) => (
            format!("{id}-hint {id}-error"),
            format!(r#"<p class="field-hint" id="{id}-hint">{{{{{key}}}}}</p>"#),
        ),
        None => (format!("{id}-error"), String::new()),
    };
    format!(
        r#"<div class="field"><label for="{id}">{{{{{label}}}}}</label><input id="{id}" {attributes} aria-describedby="{describes}">{hint}<p class="field-error" id="{id}-error" hidden></p></div>"#
    )
}

/// Two boxes, both empty: neither stands for the other. The script adds the age
/// limit and the addresses of the texts.
fn terms_fields() -> String {
    r#"<fieldset class="auth-form" data-terms><legend>{{public.terms.legend}}</legend>
  <p class="field-hint" data-terms-draft hidden>{{public.terms.draft}}</p>
  <div class="field field-check"><input id="accept-terms" type="checkbox" name="accept_terms" required aria-describedby="accept-terms-hint accept-terms-error"><label for="accept-terms">{{public.terms.accept}}</label><p class="field-hint" id="accept-terms-hint"><a href="/terms" target="_blank" rel="noopener" data-terms-link>{{public.terms.read_terms}}</a> &middot; <a href="/privacy-policy" target="_blank" rel="noopener" data-privacy-link>{{public.terms.read_privacy}}</a></p><p class="field-error" id="accept-terms-error" hidden></p></div>
  <div class="field field-check"><input id="confirm-age" type="checkbox" name="confirm_age" required aria-describedby="confirm-age-error"><label for="confirm-age" data-age-label>{{public.terms.age_loading}}</label><p class="field-error" id="confirm-age-error" hidden></p></div>
</fieldset>"#
        .to_string()
}

/// Buttons of the configured providers. Stays hidden if there are none.
const PROVIDERS: &str = r#"<section class="auth-form auth-switch" data-providers aria-labelledby="providers-title" hidden><h2 id="providers-title">{{public.provider.or}}</h2><div class="auth-form" data-provider-list></div><p class="form-feedback" role="status" aria-live="polite"></p></section>"#;

/// Why a sign-in at a provider did not work, from the address of the page.
fn problem_key(code: &str) -> &'static str {
    match code {
        "sign_in_expired" => "shell.error.sign_in_expired",
        "provider_declined" => "shell.error.provider_declined",
        "provider_unavailable" => "shell.error.provider_unavailable",
        "provider_refused" => "shell.error.provider_refused",
        "account_banned" => "shell.error.account_banned",
        "gateway_unavailable" => "shell.error.gateway_unavailable",
        "too_many" => "shell.error.too_many",
        _ => "shell.error.provider_failed",
    }
}

const FEEDBACK: &str = r#"<p class="form-feedback" role="status" aria-live="polite"></p>"#;

/// A local path to return to after signing in, or `None`.
pub(crate) fn local_path(next: &str) -> Option<&str> {
    let safe = next.starts_with('/')
        && !next.starts_with("//")
        && !next.starts_with("/login")
        && next.len() <= 512
        && !next.chars().any(|c| c == '\\' || c.is_control());
    safe.then_some(next)
}

#[derive(Default, Deserialize)]
pub(crate) struct SignInQuery {
    next: Option<String>,
    ended: Option<String>,
    problem: Option<String>,
}

fn sign_in_body(next: Option<&str>, notice: Option<&str>) -> String {
    let next = escape(next.and_then(local_path).unwrap_or("/overview"));
    let notice = notice.map_or_else(String::new, |key| {
        format!(r#"<p class="callout" role="note">{{{{{key}}}}}</p>"#)
    });
    let email = field(
        "email",
        "public.field.email",
        r#"type="email" name="email" required autocomplete="username" spellcheck="false""#,
        None,
    );
    let password = field(
        "password",
        "public.field.password",
        r#"type="password" name="password" required autocomplete="current-password""#,
        None,
    );
    let (authenticator, backup) = code_fields();
    format!(
        r#"{notice}
<form id="login-form" class="auth-form" data-auth-form="login" data-next="{next}" method="post" novalidate>
  <div data-step="password">
    {email}
    {password}
    <p class="form-aside"><a href="/forgot-password">{{{{public.login.forgot}}}}</a></p>
  </div>
  <div data-step="code" hidden>
    <h2 tabindex="-1">{{{{public.login.second_title}}}}</h2>
    <div data-method="authenticator">{authenticator}</div>
    <div data-method="backup" hidden>{backup}</div>
    <div class="button-row">
      <button type="button" class="link-button" data-switch-method>{{{{public.login.use_backup}}}}</button>
      <button type="button" class="link-button" data-back>{{{{public.login.back}}}}</button>
    </div>
  </div>
  <button type="submit" class="wide" disabled data-held>{{{{public.login.submit}}}}</button>
  {FEEDBACK}
</form>
{PROVIDERS}
<p class="auth-switch">{{{{public.login.no_account}}}} <a href="/register">{{{{public.login.register}}}}</a></p>"#
    )
}

/// Fields for a code of the authenticator app and for a backup code.
fn code_fields() -> (String, String) {
    let authenticator = field(
        "code",
        "public.login.code",
        r#"type="text" name="code" inputmode="numeric" pattern="[0-9 ]{6,7}" maxlength="7" autocomplete="one-time-code" spellcheck="false" disabled required"#,
        Some("public.login.code_hint"),
    );
    let backup = field(
        "backup-code",
        "public.login.backup",
        r#"type="text" name="backup" maxlength="64" autocomplete="off" autocapitalize="characters" spellcheck="false" disabled required"#,
        Some("public.login.backup_hint"),
    );
    (authenticator, backup)
}

pub(crate) async fn login_page(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
    Query(query): Query<SignInQuery>,
) -> Html<String> {
    let notice = match (&query.ended, &query.next) {
        _ if query.problem.is_some() => query.problem.as_deref().map(problem_key),
        (Some(_), _) => Some("public.login.ended"),
        (None, Some(_)) => Some("public.login.required"),
        (None, None) => None,
    };
    Html(render_public_page(
        &state,
        locale,
        "/login",
        &sign_in_body(query.next.as_deref(), notice),
    ))
}

/// Leads to the sign-in page, which returns to the page that was asked for.
pub(crate) fn sign_in_redirect(uri: &Uri, had_session: bool) -> Response {
    let next = uri.path_and_query().map_or("/", |path| path.as_str());
    let mut address = reqwest::Url::parse("http://site/login").expect("fixed address");
    if had_session {
        address.query_pairs_mut().append_pair("ended", "1");
    }
    address.query_pairs_mut().append_pair("next", next);
    let query = address.query().unwrap_or_default();
    Redirect::to(&format!("/login?{query}")).into_response()
}

/// Signing up with a password, or after signing in at a provider.
pub(crate) async fn register_page(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
    OriginalUri(uri): OriginalUri,
) -> Html<String> {
    let provider = uri.path() == "/oauth/register";
    let (lead, form) = if provider {
        (
            r#"<p class="lead" data-provider-lead>{{public.provider.register_lead}}</p>"#,
            r#"<form id="register-form" class="auth-form" data-auth-form="register" data-with-provider method="post" novalidate>"#,
        )
    } else {
        (
            "",
            r#"<form id="register-form" class="auth-form" data-auth-form="register" method="post" novalidate>"#,
        )
    };
    let body = [
        lead.to_string(),
        form.to_string(),
        field(
            "username",
            "public.field.username",
            r#"type="text" name="username" required minlength="3" maxlength="32" pattern="[A-Za-z0-9_\-]+" autocomplete="username" spellcheck="false""#,
            Some("public.register.username_hint"),
        ),
        field(
            "email",
            "public.field.email",
            r#"type="email" name="email" required autocomplete="email" spellcheck="false""#,
            Some("public.register.email_hint"),
        ),
        if provider {
            String::new()
        } else {
            new_password_fields()
        },
        // Shown by the script when there is a choice.
        r#"<div class="field" data-universe hidden><label for="universe">{{public.register.universe}}</label><select id="universe" name="universe" aria-describedby="universe-hint"></select><p class="field-hint" id="universe-hint">{{public.register.universe_hint}}</p></div>"#.to_string(),
        terms_fields(),
        format!(
            r#"<button type="submit" class="wide" disabled data-held>{{{{public.register.submit}}}}</button>{FEEDBACK}</form>{providers}
<p class="auth-switch">{{{{public.register.have_account}}}} <a href="/login">{{{{public.register.login}}}}</a></p>"#,
            providers = if provider { "" } else { PROVIDERS },
        ),
    ]
    .concat();
    let path = if provider {
        "/oauth/register"
    } else {
        "/register"
    };
    Html(render_public_page(&state, locale, path, &body))
}

/// The code after signing in at a provider.
pub(crate) async fn second_factor_page(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
) -> Html<String> {
    let (authenticator, backup) = code_fields();
    let body = format!(
        r#"<form id="provider-code-form" class="auth-form" data-auth-form="provider-code" method="post" novalidate>
  <div data-method="authenticator">{authenticator}</div>
  <div data-method="backup" hidden>{backup}</div>
  <div class="button-row"><button type="button" class="link-button" data-switch-method>{{{{public.login.use_backup}}}}</button></div>
  <button type="submit" class="wide" disabled data-held>{{{{public.login.submit}}}}</button>
  {FEEDBACK}
</form>
<p class="auth-switch"><a href="/login">{{{{public.login.back}}}}</a></p>"#
    );
    Html(render_public_page(
        &state,
        locale,
        "/oauth/second-factor",
        &body,
    ))
}

/// What an account has to do before it can go on playing: accept the current
/// terms or confirm its address. The script asks the API which it is.
pub(crate) async fn conditions_page(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
    Query(query): Query<SignInQuery>,
) -> Html<String> {
    let next = escape(
        query
            .next
            .as_deref()
            .and_then(local_path)
            .unwrap_or("/overview"),
    );
    let body = format!(
        r#"<p class="lead" role="status" data-conditions-lead>{{{{public.email.progress}}}}</p>
<form id="conditions-form" class="auth-form" data-auth-form="conditions" data-next="{next}" method="post" novalidate hidden>
  {terms}
  <button type="submit" class="wide" disabled data-held>{{{{public.conditions.submit}}}}</button>
  {FEEDBACK}
</form>
<form class="auth-form" data-verification method="post" novalidate hidden>
  <button type="submit" class="wide" disabled data-held>{{{{public.email.resend}}}}</button>
  {FEEDBACK}
</form>
<p class="auth-switch"><a href="/account/privacy">{{{{public.conditions.privacy}}}}</a> &middot; <button type="button" class="link-button" data-leave>{{{{public.conditions.logout}}}}</button></p>"#,
        terms = terms_fields(),
    );
    Html(render_public_page(&state, locale, "/conditions", &body))
}

/// Where a banned player appeals. The API gives the right to do so only after
/// a sign-in, as a token that lives in the page and nowhere else, so this
/// address alone leads to the sign-in page.
pub(crate) async fn appeal_page(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
) -> Html<String> {
    Html(appeal_html(&state, locale, None))
}

/// `ban` is the answer of the API to a sign-in at a provider. The script takes
/// it out of the page before anything else.
pub(crate) fn appeal_html(
    state: &AppState,
    locale: &'static Locale,
    ban: Option<&serde_json::Value>,
) -> String {
    let body = match ban {
        Some(ban) => format!(
            r#"<div data-view="appeal" data-ban="{}"></div>"#,
            // A `{{` in a reason would be a marker for a text.
            escape(&ban.to_string()).replace('{', "&#123;")
        ),
        None => r#"<p class="lead">{{public.appeal.sign_in}}</p><a class="button wide" href="/login">{{shell.login}}</a>"#.to_string(),
    };
    render_public_page(state, locale, "/appeal", &body)
}

/// Incidents as the staff describe them (ACT-026). The script reads them, so
/// the page comes even if the API does not answer.
pub(crate) async fn status_page(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
) -> Html<String> {
    let body = r#"<p class="lead">{{public.status.lead}}</p><div data-view="status" aria-busy="true"></div>"#;
    Html(render_public_page(&state, locale, "/status", body))
}

/// Stands where the operator's own terms and privacy policy belong.
pub(crate) async fn draft_page(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
    OriginalUri(uri): OriginalUri,
) -> Html<String> {
    let path = if uri.path() == "/terms" {
        "/terms"
    } else {
        "/privacy-policy"
    };
    let topics = if path == "/terms" {
        "public.draft.terms_topics"
    } else {
        "public.draft.privacy_topics"
    };
    let body = format!(
        r#"<div class="callout" role="note"><p><strong>{{{{public.draft.title}}}}</strong></p><p>{{{{public.draft.text}}}}</p></div><p>{{{{{topics}}}}}</p><p class="auth-switch"><a href="/register">{{{{public.home.register}}}}</a></p>"#
    );
    Html(render_public_page(&state, locale, path, &body))
}

fn new_password_fields() -> String {
    [
        field(
            "password",
            "public.field.new_password",
            r#"type="password" name="password" required minlength="8" maxlength="1024" autocomplete="new-password""#,
            Some("public.field.password_hint"),
        ),
        field(
            "password-confirm",
            "public.field.password_confirm",
            r#"type="password" name="password_confirm" required autocomplete="new-password""#,
            None,
        ),
    ]
    .concat()
}

pub(crate) async fn forgot_password_page(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
) -> Html<String> {
    let email = field(
        "email",
        "public.field.email",
        r#"type="email" name="email" required autocomplete="email" spellcheck="false""#,
        None,
    );
    let body = format!(
        r#"<p class="lead">{{{{public.forgot.lead}}}}</p>
<form id="forgot-form" class="auth-form" data-auth-form="forgot" method="post" novalidate>
  {email}
  <button type="submit" class="wide" disabled data-held>{{{{public.forgot.submit}}}}</button>
  {FEEDBACK}
</form>
<p class="auth-switch"><a href="/login">{{{{public.back_to_login}}}}</a></p>"#
    );
    Html(render_public_page(
        &state,
        locale,
        "/forgot-password",
        &body,
    ))
}

pub(crate) async fn reset_password_page(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
) -> Html<String> {
    let body = format!(
        r#"<p class="lead">{{{{public.reset.lead}}}}</p>
<form id="reset-form" class="auth-form" data-auth-form="reset" method="post" novalidate>
  {fields}
  <button type="submit" class="wide" disabled data-held>{{{{public.reset.submit}}}}</button>
  {FEEDBACK}
</form>
<p class="auth-switch"><a href="/forgot-password">{{{{public.reset.new_link}}}}</a></p>"#,
        fields = new_password_fields(),
    );
    Html(render_public_page(&state, locale, "/reset-password", &body))
}

/// The pages behind links that confirm something about an email address. The
/// player presses a button: mail scanners open links, and must not confirm.
pub(crate) async fn email_link_page(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
    OriginalUri(uri): OriginalUri,
) -> Html<String> {
    let (path, action, lead, submit) = match uri.path() {
        "/confirm-email" => (
            "/confirm-email",
            "confirm",
            "public.email.confirm_lead",
            "public.email.confirm_submit",
        ),
        "/undo-email" => (
            "/undo-email",
            "undo",
            "public.email.undo_lead",
            "public.email.undo_submit",
        ),
        _ => (
            "/verify-email",
            "verify",
            "public.email.verify_lead",
            "public.email.verify_submit",
        ),
    };
    let resend = if action == "verify" {
        r#"<button type="button" class="secondary wide" data-resend>{{public.email.resend}}</button>"#
    } else {
        ""
    };
    let body = format!(
        r#"<p class="lead">{{{{{lead}}}}}</p>
<form class="auth-form" data-auth-form="email" data-action="{action}" method="post" novalidate>
  <button type="submit" class="wide" disabled data-held>{{{{{submit}}}}}</button>
  {resend}
  {FEEDBACK}
</form>
<p class="auth-switch"><a href="/login">{{{{public.back_to_login}}}}</a></p>"#
    );
    Html(render_public_page(&state, locale, path, &body))
}

pub(crate) async fn home_page(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
) -> Html<String> {
    let worlds: String = (0..6)
        .map(|index| {
            format!(
                r#"<li><img src="{}" alt="" width="96" height="96" loading="lazy"></li>"#,
                url(&format!("world-{index}.webp"))
            )
        })
        .collect();
    let feature = |name: &str, title: &str, text: &str| {
        format!(
            r#"<li>{}<h2>{{{{{title}}}}}</h2><p>{{{{{text}}}}}</p></li>"#,
            icon(name)
        )
    };
    let body = format!(
        r#"<main id="content" class="landing" tabindex="-1">
  <section class="landing-hero">
    <h1>{{{{public.home.title}}}}</h1>
    <p>{{{{public.home.lead}}}}</p>
    <div class="button-row"><a class="button" href="/register">{{{{public.home.register}}}}</a><a class="button secondary" href="/login">{{{{public.home.login}}}}</a></div>
  </section>
  <ul class="worlds" aria-hidden="true">{worlds}</ul>
  <ul class="landing-features">{colony}{fleet}{alliance}</ul>
</main>"#,
        colony = feature("buildings", "public.home.colony", "public.home.colony_text"),
        fleet = feature("fleet", "public.home.fleet", "public.home.fleet_text"),
        alliance = feature(
            "alliance",
            "public.home.alliance",
            "public.home.alliance_text"
        ),
    );
    Html(public_document(&state, locale, "/", "landing-page", &body))
}

pub(crate) fn render_public_page(
    state: &AppState,
    locale: &'static Locale,
    path: &str,
    template: &str,
) -> String {
    let body = format!(
        r#"<main id="content" class="public-page" tabindex="-1">
  <h1>{{{{{}}}}}</h1>
  <noscript><p class="callout">{{{{public.needs_script}}}}</p></noscript>
  <p class="callout still-loading" data-still-loading>{{{{public.still_loading}}}}</p>
  {template}
</main>"#,
        crate::i18n::page_key(path)
    );
    public_document(state, locale, path, "auth-page", &body)
}

/// Pages for signing in and up, and for getting back in: the sky behind them
/// moves (UIX-040). Pages to read stay still.
const LIVING_SKY: &[&str] = &[
    "/login",
    "/register",
    "/forgot-password",
    "/reset-password",
    "/verify-email",
    "/confirm-email",
    "/undo-email",
    "/oauth/register",
    "/oauth/second-factor",
];

/// Header, contents and footer of a page without a session.
fn public_document(
    state: &AppState,
    locale: &'static Locale,
    path: &str,
    class: &str,
    template: &str,
) -> String {
    let header = r##"<a class="skip-link" href="#content">{{shell.skip}}</a>
<header class="public-header">@back@brand@languages<nav aria-label="{{shell.nav.account}}"><a href="/login">{{shell.login}}</a><a class="button secondary" href="/register">{{shell.register}}</a></nav></header>"##;
    // A tab for staff is no app.
    let is_app = path != "/staff-view";
    let install = if is_app {
        install_line(locale)
    } else {
        String::new()
    };
    let body = format!(
        "{}\n{}\n{}",
        locale
            .render(header)
            .replace("@back", &back_button(locale))
            .replace("@brand", &brand("/"))
            .replace(
                "@languages",
                &language_menu(locale, path, state.developer_pages)
            ),
        locale.render(template),
        foot_line(locale, path, &install),
    );
    let mut meta = if is_app {
        crate::install::head(state, locale)
    } else {
        String::new()
    };
    if LIVING_SKY.contains(&path) {
        meta.push_str(&format!(
            "\n  <meta name=\"sky\" content=\"{}\" data-surface=\"{}\" data-band=\"{}\" data-moon=\"{}\">",
            url("sky.js"),
            url("sky-surface.webp"),
            url("sky-band.webp"),
            url("sky-moon.webp"),
        ));
    }
    Document {
        locale,
        title: locale.page_title(path),
        meta: &meta,
        attributes: &format!(r#"class="public {class}""#),
        body: &body,
        script: "public.js",
    }
    .render()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    async fn page(request: axum::http::request::Builder) -> (StatusCode, String) {
        let response = test_router()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn every_public_page_opens_without_a_session() {
        for (path, content) in [
            ("/", "landing-hero"),
            ("/index.html", "landing-hero"),
            ("/login", r#"data-auth-form="login""#),
            ("/register", r#"data-auth-form="register""#),
            ("/forgot-password", r#"data-auth-form="forgot""#),
            ("/reset-password", r#"data-auth-form="reset""#),
            ("/verify-email", r#"data-action="verify""#),
            ("/confirm-email", r#"data-action="confirm""#),
            ("/undo-email", r#"data-action="undo""#),
            ("/oauth/register", "data-with-provider"),
            ("/oauth/second-factor", r#"data-auth-form="provider-code""#),
            ("/conditions", r#"data-auth-form="conditions""#),
            ("/terms", "Placeholder"),
            ("/privacy-policy", "Placeholder"),
            ("/status", r#"data-view="status""#),
        ] {
            let (status, html) = page(Request::get(path)).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            assert!(html.contains(content), "{path}");
            assert!(!html.contains("{{"), "{path}");
        }
    }

    #[tokio::test]
    async fn sign_in_takes_an_authenticator_or_a_backup_code() {
        let (_, html) = page(Request::get("/login")).await;
        assert!(html.contains(r#"autocomplete="one-time-code""#));
        assert!(html.contains(r#"name="backup""#));
        // Hidden and disabled until the API asks for a code.
        assert!(html.contains(r#"<div data-step="code" hidden>"#));
    }

    #[tokio::test]
    async fn sign_in_remembers_the_page_and_says_why_it_is_there() {
        for (address, next, notice) in [
            ("/login", "/overview", None),
            (
                "/login?next=%2Ffleet%3Fto%3D1%26x%3D%2522",
                "/fleet?to=1&amp;x=%22",
                Some("Log in to see this page."),
            ),
            (
                "/login?ended=1&next=%2F%2Fevil.example",
                "/overview",
                Some("Your session has ended."),
            ),
        ] {
            let (_, html) = page(Request::get(address)).await;
            assert!(
                html.contains(&format!(r#"data-next="{next}""#)),
                "{address}"
            );
            assert_eq!(
                html.contains(r#"class="callout" role="note""#),
                notice.is_some()
            );
            assert!(html.contains(notice.unwrap_or_default()), "{address}");
        }
    }

    #[test]
    fn the_redirect_keeps_the_address_and_nothing_can_leave_its_place() {
        let uri = "/fleet?to=1%3A2&x=a+b".parse().unwrap();
        for (had_session, expected) in [
            (false, "/login?next=%2Ffleet%3Fto%3D1%253A2%26x%3Da%2Bb"),
            (
                true,
                "/login?ended=1&next=%2Ffleet%3Fto%3D1%253A2%26x%3Da%2Bb",
            ),
        ] {
            let response = sign_in_redirect(&uri, had_session);
            assert_eq!(response.status(), StatusCode::SEE_OTHER);
            assert_eq!(response.headers()["location"], expected);
        }
    }

    #[tokio::test]
    async fn a_problem_at_a_provider_is_told_in_our_words() {
        for (code, text) in [
            ("provider_declined", "You did not finish"),
            ("%3Cscript%3E", "Logging in there did not work"),
        ] {
            let (_, html) = page(Request::get(format!("/login?problem={code}"))).await;
            assert!(html.contains(text), "{code}");
            assert!(!html.contains("<script>"), "{code}");
        }
    }

    /// Terms and age are asked for one by one, whichever way somebody signs up.
    #[tokio::test]
    async fn both_boxes_start_empty_and_nothing_else_is_asked_with_them() {
        for path in ["/register", "/oauth/register", "/conditions"] {
            let (_, html) = page(Request::get(path)).await;
            assert_eq!(html.matches(r#"type="checkbox""#).count(), 2, "{path}");
            assert!(!html.contains("checked"), "{path}");
            for name in ["accept_terms", "confirm_age"] {
                assert!(
                    html.contains(&format!(r#"name="{name}" required"#)),
                    "{path}"
                );
            }
            assert!(!html.to_lowercase().contains("marketing"), "{path}");
        }
        let (_, html) = page(Request::get("/oauth/register")).await;
        assert!(!html.contains(r#"type="password""#));
    }

    /// The sky moves where somebody signs in, and nowhere else (UIX-040).
    #[tokio::test]
    async fn only_the_pages_for_signing_in_have_a_moving_sky() {
        for path in LIVING_SKY {
            let (_, html) = page(Request::get(*path)).await;
            assert!(html.contains(r#"<meta name="sky" content="#), "{path}");
            assert!(html.contains(r#"class="public auth-page""#), "{path}");
        }
        for path in ["/", "/conditions", "/help"] {
            let (_, html) = page(Request::get(path)).await;
            assert!(!html.contains(r#"<meta name="sky""#), "{path}");
        }
    }

    /// The script needs these to offer a universe.
    #[tokio::test]
    async fn registration_has_a_hidden_choice_of_universe() {
        let (_, html) = page(Request::get("/register")).await;
        assert!(html.contains(r#"data-universe hidden"#));
        assert!(html.contains(r#"<select id="universe" name="universe""#));
    }

    #[test]
    fn only_local_paths_are_remembered() {
        for next in ["/fleet", "/galaxy?galaxy=1&system=2"] {
            assert_eq!(local_path(next), Some(next));
        }
        for next in [
            "",
            "fleet",
            "//evil.example",
            "/\\evil.example",
            "https://evil.example",
            "/login?next=/login",
            "/a\nb",
        ] {
            assert_eq!(local_path(next), None, "{next:?}");
        }
    }
}
