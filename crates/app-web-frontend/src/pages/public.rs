//! Pages anyone can open: landing, sign-in, registration, account recovery and
//! the pages behind links in emails.
//!
//! Links in emails carry their token after `#`, for example
//! `/reset-password#token=...`. Browsers do not send that part, so the token
//! reaches neither logs nor other sites.

use axum::extract::{Extension, OriginalUri, Query};
use axum::http::{header, HeaderMap, Uri};
use axum::response::{Html, IntoResponse, Redirect, Response};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use super::{AccessLevel, RouteEntry};
use crate::i18n::{Language, Locale};
use crate::layout::{back_button, brand, escape, footer, icon, install_line, Document};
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
    public("/returns", "Returns and Refunds"),
    public("/privacy-policy", "Privacy Policy"),
    public("/impressum", "Legal Notice"),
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
  <div class="field field-check"><input id="accept-terms" type="checkbox" name="accept_terms" required aria-describedby="accept-terms-hint accept-terms-error"><label for="accept-terms">{{public.terms.accept}}</label><p class="field-hint" id="accept-terms-hint"><a href="/terms" target="_blank" rel="noopener noreferrer" data-terms-link>{{public.terms.read_terms}}</a> &middot; <a href="/privacy-policy" target="_blank" rel="noopener noreferrer" data-privacy-link>{{public.terms.read_privacy}}</a></p><p class="field-error" id="accept-terms-error" hidden></p></div>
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
    let (authenticator, backup) = code_fields();
    let mail_code = field(
        "login-mail-code",
        "public.login.mail_code",
        r#"type="text" name="mailCode" maxlength="200" autocomplete="one-time-code" spellcheck="false" autocapitalize="off" disabled required"#,
        Some("public.login.mail_hint"),
    );
    format!(
        r#"{notice}
<section class="auth-form" data-mail-link hidden>
  <p>{{{{public.login.mail_transfer_hint}}}}</p>
  <button type="button" class="wide" data-transfer>{{{{public.login.mail_transfer}}}}</button>
  <p role="status" data-transfer-status></p>
  <a class="button secondary wide" href="/login">{{{{public.back_to_login}}}}</a>
</section>
<form id="login-form" class="auth-form" data-auth-form="login" data-next="{next}" method="post" novalidate>
  <div data-step="password">
    {email}
    <div class="field">
      <div class="login-password-label"><label for="password">{{{{public.field.password}}}}</label>
        <a href="/forgot-password">{{{{public.login.forgot}}}}</a></div>
      <input id="password" type="password" name="password" required autocomplete="current-password" aria-describedby="password-error">
      <p class="field-error" id="password-error" hidden></p>
    </div>
  </div>
  <div data-step="code" hidden>
    <h2 tabindex="-1">{{{{public.login.second_title}}}}</h2>
    <button type="button" class="secondary wide" data-passkey hidden>{{{{public.passkey.use}}}}</button>
    <button type="button" class="secondary wide" data-mail-send hidden>{{{{public.login.mail_send}}}}</button>
    <div data-method="mail" hidden>{mail_code}</div>
    <div data-method="authenticator">{authenticator}</div>
    <div data-method="backup" hidden>{backup}</div>
    <div class="button-row">
      <button type="button" class="link-button" data-switch-method>{{{{public.login.use_backup}}}}</button>
      <button type="button" class="link-button" data-back>{{{{public.login.back}}}}</button>
    </div>
  </div>
  <p class="field-hint" id="login-terms">{{{{public.login.agreement}}}}
    <span><a href="/terms" target="_blank" rel="noopener noreferrer">{{{{public.terms.read_terms}}}}</a> &middot;
    <a href="/privacy-policy" target="_blank" rel="noopener noreferrer">{{{{public.terms.read_privacy}}}}</a></span>
  </p>
  <button type="submit" class="wide" aria-describedby="login-terms" disabled data-held>{{{{public.login.submit}}}}</button>
  {FEEDBACK}
</form>
{PROVIDERS}
<a class="auth-switch create-link" href="/register">{{{{public.login.register}}}}</a>"#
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
        r#"<div class="auth-form register-identity">"#.to_string(),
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
        r#"</div><div class="auth-form register-world"><div class="field" data-universe hidden><label for="universe">{{public.register.universe}}</label><select id="universe" name="universe" aria-describedby="universe-hint"></select><p class="field-hint" id="universe-hint">{{public.register.universe_hint}}</p></div>
<button type="button" class="secondary" data-world-rules aria-haspopup="dialog" hidden></button>
<p class="callout" data-signup-announcement dir="auto" aria-live="polite" hidden></p>
<p class="callout" data-approval aria-live="polite" hidden></p>
<p class="callout" data-launch hidden></p>
<div class="field" hidden><label for="invitation">{{public.register.invite}}</label><input id="invitation" name="invitation" autocomplete="off" spellcheck="false" autocapitalize="off" disabled></div>"#.to_string(),
        terms_fields(),
        format!(
            r#"<button type="submit" class="wide" disabled data-held>{{{{public.register.submit}}}}</button>{FEEDBACK}</div></form>{providers}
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
  <button type="button" class="secondary wide" data-passkey hidden>{{{{public.passkey.use}}}}</button>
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

type Disclosures = BTreeMap<String, String>;

/// Public information only. No session or other browser headers go upstream.
async fn disclosures(state: &AppState) -> Option<Disclosures> {
    #[derive(Deserialize)]
    struct Answer {
        success: bool,
        data: Disclosures,
    }
    let answer = state
        .http_client
        .get(format!("{}/api/auth/legal", state.api_gateway_url))
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json::<Answer>()
        .await
        .ok()?;
    answer.success.then_some(answer.data)
}

/// Accept a local document or an HTTPS publication. No policy can point
/// to itself or another redirect on this site, even via dot segments.
fn policy_target(value: &str, headers: &HeaderMap) -> Option<String> {
    if value.contains('\\') || value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let local = value.starts_with('/') && !value.starts_with("//");
    let url = if local {
        reqwest::Url::parse("https://site.invalid/")
            .ok()?
            .join(value)
            .ok()?
    } else {
        if value.strip_prefix("https://")?.starts_with('/') {
            return None;
        }
        reqwest::Url::parse(value).ok()?
    };
    if !url.username().is_empty() || url.password().is_some() || !url.has_host() {
        return None;
    }
    let same_site = local
        || headers
            .get(header::HOST)
            .and_then(|host| host.to_str().ok())
            .and_then(|host| host.parse::<axum::http::uri::Authority>().ok())
            .is_some_and(|host| {
                host.host()
                    .trim_end_matches('.')
                    .eq_ignore_ascii_case(url.host_str().unwrap_or_default().trim_end_matches('.'))
            });
    if same_site
        && matches!(
            url.path().trim_end_matches('/'),
            "/terms" | "/privacy-policy" | "/returns"
        )
    {
        return None;
    }
    if local {
        // Normalising /folder/..//host must not produce a network-path reference.
        let target = url.as_str().strip_prefix("https://site.invalid")?;
        (!target.starts_with("//")).then(|| target.to_owned())
    } else {
        Some(url.to_string())
    }
}

fn legal_details(locale: &Locale, details: &Disclosures) -> String {
    let mut rows = String::new();
    for (label, fields) in [
        ("public.legal.operator", &["operator", "address"][..]),
        ("shell.contact", &["email", "phone"]),
        ("public.legal.representative", &["representative"]),
        ("public.legal.register", &["register"]),
        ("public.legal.vat", &["vat"]),
        ("public.legal.authority", &["authority"]),
        ("public.legal.dpo", &["dpo"]),
        ("public.legal.adr", &["adr"]),
        ("public.legal.accessibility", &["accessibility"]),
        ("public.legal.withdrawal", &["withdrawal"]),
        ("public.legal.report", &["report"]),
        ("public.legal.regulated", &["regulated"]),
        ("public.legal.notice", &["notice"]),
    ] {
        let value = fields
            .iter()
            .filter_map(|field| details.get(*field))
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if !value.is_empty() {
            rows.push_str(&format!(
                r#"<div><dt>{}</dt><dd dir="auto">{}</dd></div>"#,
                escape(locale.text(label)),
                escape(&value)
            ));
        }
    }
    if rows.is_empty() {
        format!(
            r#"<p class="callout">{}</p>"#,
            escape(locale.text("public.legal.pending"))
        )
    } else {
        format!(r#"<dl class="legal-details">{rows}</dl>"#)
    }
}

pub(crate) async fn legal_page(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let path = uri.path();
    let details = disclosures(&state).await.unwrap_or_default();
    let reader = uri
        .query()
        .is_some_and(|query| query.split('&').any(|pair| pair == "reader=1"));
    let render = |mut fragment: String| {
        if path == "/returns" {
            fragment.insert_str(0, &locale.render(
                r#"<p class="button-row"><a class="button" href="/support?category=withdrawal">{{social.support.withdrawal}}</a>
                <a href="/support?category=refund">{{social.support.refund}}</a>
                <a href="/support?category=nonconformity">{{social.support.nonconformity}}</a></p>
                <p>{{public.returns.online}}</p>
                <details><summary>{{public.returns.model}}</summary><p>{{public.returns.statement}}</p></details>"#,
            ));
        } else if path == "/privacy-policy" {
            fragment.insert_str(
                0,
                &locale.render(
                    r#"<p><a href="/support?category=privacy">{{social.support.privacy}}</a></p>"#,
                ),
            );
        }
        // The fragment is already translated and escaped. Insert it only after
        // the document templating pass so text such as {{shell.login}} survives.
        let body = if reader {
            fragment
        } else {
            let template = format!(
                r#"<main id="content" class="public-page" tabindex="-1"><h1>{{{{{}}}}}</h1>@legal-content</main>"#,
                crate::i18n::page_key(path)
            );
            public_document(&state, locale, path, "auth-page", &template)
                .replace("@legal-content", &fragment)
        };
        ([(header::CACHE_CONTROL, "no-store")], Html(body)).into_response()
    };
    if path == "/impressum" {
        let mut links = locale.render(r#"<p class="legal-links">
            <a href="https://consumer-redress.ec.europa.eu/" target="_blank" rel="noopener noreferrer">{{public.legal.adr}}</a>"#);
        let complaints = details
            .get("complaintsLabel")
            .filter(|s| !s.is_empty())
            .map_or(locale.text("shell.complaints"), String::as_str);
        let url = details
            .get("complaintsUrl")
            .map_or("https://www.livroreclamacoes.pt/", String::as_str);
        let other = details
            .get("footerLinks")
            .into_iter()
            .flat_map(|text| text.lines())
            .filter_map(|line| line.split_once('|'));
        for (name, url) in std::iter::once((complaints, url)).chain(other) {
            if let Some(target) =
                policy_target(url.trim(), &headers).filter(|s| s.starts_with("https://"))
            {
                links.push_str(&format!(
                    r#"<a href="{}" target="_blank" rel="noopener noreferrer">{}</a>"#,
                    escape(&target),
                    escape(name.trim())
                ));
            }
        }
        links.push_str("</p>");
        return render(legal_details(locale, &details) + &links);
    }
    let (text, key, label, topics) = if path == "/terms" {
        (
            "termsText",
            "termsUrl",
            "public.terms.read_terms",
            "public.draft.terms_topics",
        )
    } else if path == "/returns" {
        ("returnsText", "returnsUrl", "page.returns", "")
    } else {
        (
            "privacyText",
            "privacyUrl",
            "public.terms.read_privacy",
            "public.draft.privacy_topics",
        )
    };
    if let Some(text) = details
        .get(text)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        return render(format!(
            r#"<div class="legal-document" dir="auto">{}</div>"#,
            escape(text)
        ));
    }
    if let Some(target) = details
        .get(key)
        .and_then(|value| policy_target(value, &headers))
    {
        if reader {
            return render(format!(
                r#"<p><a href="{}" target="_blank" rel="noopener noreferrer">{}</a></p>"#,
                escape(&target),
                escape(locale.text(label))
            ));
        }
        return ([(header::CACHE_CONTROL, "no-store")], Redirect::to(&target)).into_response();
    }
    if path == "/returns" {
        let mut policy = locale.render(
            r#"<div class="returns-policy"><p>{{public.returns.scope}}</p>
            <h2>{{public.returns.withdraw}}</h2><p>{{public.returns.period}}</p>
            <h2>{{public.returns.problems}}</h2><p>{{public.returns.fault}}</p>
            <h2>{{public.returns.request}}</h2><p>{{public.returns.contact}}</p>
            <p><a href="/impressum">{{page.impressum}}</a></p>"#,
        );
        for field in ["email", "withdrawal"] {
            if let Some(value) = details.get(field).filter(|s| !s.trim().is_empty()) {
                policy.push_str(&format!(
                    r#"<p class="legal-document" dir="auto">{}</p>"#,
                    escape(value)
                ));
            }
        }
        policy.push_str(&locale.render(
            r#"<h2>{{public.returns.refunds}}</h2><p>{{public.returns.credit}}</p></div>"#,
        ));
        return render(policy);
    }
    let mut body = locale.render(&format!(
        r#"<div class="callout" role="note"><p><strong>{{{{public.draft.title}}}}</strong></p><p>{{{{public.draft.text}}}}</p></div><p>{{{{{topics}}}}}</p>"#
    ));
    if !reader {
        body.push_str(&locale.render(
            r#"<p class="auth-switch"><a href="/register">{{public.home.register}}</a></p>"#,
        ));
    }
    render(body)
}

fn new_password_fields() -> String {
    [
        field(
            "password",
            "public.field.new_password",
            r#"type="password" name="password" required maxlength="1024" autocomplete="new-password""#,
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

const NEWEST_UNIVERSE: &str = r#"<section class="newest-universe" data-newest-universe aria-labelledby="latest-title" hidden><h2 id="latest-title">{{public.intro.latest}}</h2></section>"#;

pub(crate) async fn home_page(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
) -> Html<String> {
    let feature = |title: &str, text: &str, image: &str, name: &str, stats: &str| {
        format!(
            r#"<li>
  <div class="sample-art"><img src="{image}" alt="" loading="lazy" decoding="async">
    <span>{{{{commerce.preview.sample}}}}</span></div>
  <div class="sample-content"><h2>{title}</h2><strong>{name}</strong>
    <dl>{stats}</dl><p>{text}</p></div>
</li>"#
        )
    };
    let body = format!(
        r#"<main id="content" class="landing" tabindex="-1">
  <section class="landing-hero">
    <h1>{{{{public.home.title}}}}</h1>
    <p>{{{{public.home.lead}}}}</p>
    <div class="button-row"><a class="button" href="/register">{{{{public.home.register}}}}</a><a class="button secondary" href="/login">{{{{public.home.login}}}}</a></div>
  </section>
  {NEWEST_UNIVERSE}
  <ul class="landing-features">{colony}{fleet}{alliance}</ul>
</main>"#,
        colony = feature(
            "{{public.home.colony}}",
            "{{public.home.colony_text}}",
            &crate::objects::example_url("shipyard"),
            "{{gameplay.building.shipyard}}",
            r#"<div><dt>{{gameplay.levels.level}}</dt><dd>11 → <b>12</b></dd></div>
               <div><dt>{{public.home.yard_speed}}</dt><dd>12× → <b>13×</b></dd></div>"#,
        ),
        fleet = feature(
            "{{public.home.fleet}}",
            "{{public.home.fleet_text}}",
            &crate::objects::example_url("destroyer"),
            "{{gameplay.unit.destroyer}}",
            r#"<div><dt>{{gameplay.spec.attack}}</dt><dd>2 000</dd></div>
               <div><dt>{{gameplay.spec.shield}}</dt><dd>500</dd></div>
               <div><dt>{{gameplay.spec.integrity}}</dt><dd>110 000</dd></div>"#,
        ),
        alliance = feature(
            "{{public.home.alliance}}",
            "{{public.home.alliance_text}}",
            url("alliance-960.webp"),
            "[VGR] Vanguard",
            r#"<div><dt>{{social.rank.position}}</dt><dd><b>#1</b></dd></div>
               <div><dt>{{social.members}}</dt><dd>30</dd></div>
               <div><dt>{{social.points}}</dt><dd>842 516 900</dd></div>"#,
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
    let body = if matches!(path, "/login" | "/register" | "/oauth/register") {
        let symbol = if path == "/login" { "lock" } else { "account" };
        body.replacen(
            "<h1>",
            &format!("<h1 class=\"auth-title\">{}", icon(symbol)),
            1,
        )
    } else {
        body
    };
    let body = if path == "/login" {
        format!(r#"<div class="login-pair">{body}{NEWEST_UNIVERSE}</div>"#)
    } else {
        body
    };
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
<header class="public-header">@back@brand@account</header>"##;
    let account = if matches!(path, "/" | "/login" | "/register" | "/oauth/register") {
        String::new()
    } else {
        locale.render(r#"<nav aria-label="{{shell.nav.account}}"><a href="/login">{{shell.login}}</a><a class="button secondary" href="/register">{{shell.register}}</a></nav>"#)
    };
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
            .replace("@account", &account),
        locale.render(template),
        footer(locale, path, state.developer_pages, &install),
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
        let mut state = test_state();
        state.api_gateway_url = NO_GATEWAY.to_owned();
        let response = crate::build_router_with_state(state)
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[test]
    fn policy_redirects_stay_local_or_use_https_without_loops() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "game.example:443".parse().unwrap());
        for target in [
            "http://elsewhere.test/terms",
            "javascript:alert(1)",
            "//elsewhere.test",
            "/a/..//elsewhere.test",
            "/\\elsewhere.test",
            "/returns?reader=1",
            "/terms#topic",
            "/privacy-policy?lang=en",
            "https://GAME.example/a/../terms",
            "https://game.example./privacy-policy",
            "https://user:pass@docs.example/info",
            "https://docs.example/\r\nlocation:bad",
        ] {
            assert_eq!(policy_target(target, &headers), None, "{target}");
        }
        for target in ["/help/legal?lang=en", "https://docs.example/terms"] {
            assert_eq!(policy_target(target, &headers).as_deref(), Some(target));
        }
    }

    #[tokio::test]
    async fn legal_pages_fetch_public_data_without_credentials_and_escape_it_once() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let upstream = axum::Router::new().route("/api/auth/legal", axum::routing::get(|headers: HeaderMap| async move {
            assert!(!headers.contains_key(header::AUTHORIZATION));
            assert!(!headers.contains_key(header::COOKIE));
            axum::Json(serde_json::json!({"success": true, "data": {
                "operator": "<b>Games & Co</b> {{shell.login}}",
                "address": "First line\nSecond line", "email": "support@example.org", "phone": "+1234",
                "notice": "<script>alert(1)</script>", "vat": "   ", "unexpected": "private",
                "returnsUrl": "https://docs.example/returns",
                "termsUrl": "https://docs.example/terms",
                "privacyUrl": "/help/privacy"
            }}))
        }));
        let server = tokio::spawn(
            axum::Server::from_tcp(listener)
                .unwrap()
                .serve(upstream.into_make_service()),
        );
        let mut state = test_state();
        state.api_gateway_url = format!("http://{address}");
        let site = crate::build_router_with_state(state);
        for (path, target) in [
            ("/returns", Some("https://docs.example/returns")),
            ("/terms", Some("https://docs.example/terms")),
            ("/privacy-policy", Some("/help/privacy")),
            ("/impressum", None),
        ] {
            let fragment = legal_reader(&site, path).await;
            if let Some(target) = target {
                assert!(fragment.contains(&format!(
                    r#"href="{target}" target="_blank" rel="noopener noreferrer""#
                )));
                assert!(!fragment.contains("Placeholder"));
            } else {
                assert!(fragment.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
                assert!(fragment.contains("{{shell.login}}"));
            }
            let response = site
                .clone()
                .oneshot(
                    Request::get(path)
                        .header(header::HOST, "game.example")
                        .header(header::COOKIE, "universus_token=fake")
                        .header(header::AUTHORIZATION, "Bearer fake")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            if let Some(target) = target {
                assert_eq!(response.status(), StatusCode::SEE_OTHER);
                assert_eq!(response.headers()[header::LOCATION], target);
                assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
                continue;
            }
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
            let page = String::from_utf8(bytes.to_vec()).unwrap();
            assert!(page.contains(&fragment));
            assert!(page.contains("&lt;b&gt;Games &amp; Co&lt;/b&gt; {{shell.login}}"));
            assert!(page.contains("First line\nSecond line"));
            assert!(page.contains("support@example.org\n+1234"));
            assert!(page.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
            assert!(
                !page.contains("<script>alert")
                    && !page.contains("VAT ID")
                    && !page.contains(">private<")
            );
            assert!(page.contains("https://consumer-redress.ec.europa.eu/"));
            assert!(page.contains("https://www.livroreclamacoes.pt/"));
        }
        server.abort();
    }

    async fn legal_reader(site: &axum::Router, path: &str) -> String {
        let response = site
            .clone()
            .oneshot(
                Request::get(format!("{path}?lang=en&reader=1"))
                    .header(header::HOST, "game.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
        let fragment = String::from_utf8(bytes.to_vec()).unwrap();
        for marker in [
            "<html",
            "<main",
            "<script",
            "<nav",
            "/register",
            "<header",
            "<footer",
        ] {
            assert!(!fragment.contains(marker), "{fragment}");
        }
        fragment
    }

    #[tokio::test]
    async fn legal_text_takes_priority_over_redirects_and_matches_the_reader() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let upstream = axum::Router::new().route(
            "/api/auth/legal",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({"success": true, "data": {
                    "termsUrl": "https://docs.example/terms",
                    "privacyUrl": "https://docs.example/privacy",
                    "returnsText": "Returns\n\n<script> & {{shell.login}}",
                    "termsText": "Conditions\n\n<script> & {{shell.login}}",
                    "privacyText": "Privacy\n\n<script> & {{shell.login}}"
                }}))
            }),
        );
        let server = tokio::spawn(
            axum::Server::from_tcp(listener)
                .unwrap()
                .serve(upstream.into_make_service()),
        );
        let mut state = test_state();
        state.api_gateway_url = format!("http://{address}");
        let site = crate::build_router_with_state(state);
        for (path, label) in [
            ("/returns", "Returns"),
            ("/terms", "Conditions"),
            ("/privacy-policy", "Privacy"),
        ] {
            let fragment = legal_reader(&site, path).await;
            assert!(fragment.contains(&format!(
                "{label}\n\n&lt;script&gt; &amp; {{{{shell.login}}}}"
            )));
            let response = site
                .clone()
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
            let html = String::from_utf8(bytes.to_vec()).unwrap();
            assert!(html.contains(&fragment));
            assert!(!html.contains("docs.example"));
            assert!(!html.contains("Placeholder"));
            let (_, draft) = page(Request::get(format!("{path}?reader=1"))).await;
            if path == "/returns" {
                for content in [&draft, &fragment] {
                    assert!(content.contains("Withdraw from contract here"));
                    assert!(content.contains("/support?category=refund"));
                    assert!(content.contains("Optional withdrawal form"));
                }
                assert!(draft.contains("14 days") && draft.contains("gift recipient"));
                assert!(draft.contains(r#"href="/impressum""#));
            } else {
                assert!(draft.contains("Placeholder"));
            }
            assert!(!draft.contains("/register"));
        }
        server.abort();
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
            ("/returns", "14 days"),
            ("/privacy-policy", "Placeholder"),
            (
                "/impressum",
                "The operator has not yet published these details.",
            ),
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
        assert!(html.contains("data-passkey hidden"));
        let (_, provider) = page(Request::get("/oauth/second-factor")).await;
        assert!(provider.contains("data-passkey hidden"));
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

    #[tokio::test]
    async fn landing_examples_use_available_game_art_and_localized_stats() {
        let (_, html) = page(Request::get("/")).await;
        assert!(html.contains("Vanguard") && html.contains("13×") && !html.contains("{{"));
        for src in [
            crate::objects::example_url("shipyard"),
            crate::objects::example_url("destroyer"),
            url("alliance-960.webp").to_string(),
        ] {
            assert!(html.contains(&src));
            let response = crate::build_router_with_state(test_state())
                .oneshot(Request::get(src).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
        }
    }

    /// Terms and age are asked for one by one, whichever way somebody signs up.
    #[tokio::test]
    async fn both_boxes_start_empty_and_nothing_else_is_asked_with_them() {
        for path in ["/register", "/oauth/register", "/conditions"] {
            let (_, html) = page(Request::get(path)).await;
            assert_eq!(html.matches(r#"type="checkbox""#).count(), 2, "{path}");
            assert!(!html.contains("checked"), "{path}");
            assert!(html.contains(
                r#"href="/terms" target="_blank" rel="noopener noreferrer" data-terms-link"#
            ));
            assert!(html.contains(r#"href="/privacy-policy" target="_blank" rel="noopener noreferrer" data-privacy-link"#));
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

    #[tokio::test]
    async fn login_explains_agreement_before_submit_without_a_registration_checkbox() {
        let (_, html) = page(Request::get("/login")).await;
        let (_, notice) = html.split_once(r#"id="login-terms""#).unwrap();
        let (notice, _) = notice
            .split_once(r#"aria-describedby="login-terms""#)
            .unwrap();
        assert!(notice.contains("By logging in, you agree to the terms of use."));
        for path in ["/terms", "/privacy-policy"] {
            assert!(notice.contains(&format!(
                r#"href="{path}" target="_blank" rel="noopener noreferrer""#
            )));
        }
        assert!(!html.contains("accept_terms"));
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
