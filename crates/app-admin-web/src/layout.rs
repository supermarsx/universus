//! The HTML around every page: the shell for staff, and the plain page for
//! everybody who is not in yet.

use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};

use crate::locale::{self, escape, Locale};
use crate::pages::{self, AdminPage};
use crate::session::{Refusal, Staff, Step, Visitor};
use crate::site::Visit;
use crate::steps;

/// A decorative icon from `static/icons.svg` of the player site.
pub(crate) fn icon(base: &str, name: &str) -> String {
    format!(
        r##"<svg class="icon i-{name}" aria-hidden="true" focusable="false"><use href="{base}/assets/icons.svg#{name}"/></svg>"##
    )
}

fn document(visit: &Visit, title: &str, meta: &str, attributes: &str, body: &str) -> String {
    let base = &visit.base;
    format!(
        r#"<!doctype html>
<html lang="{language}" dir="ltr">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1">
  <meta name="theme-color" content="{theme}">
  <meta name="color-scheme" content="dark">
  <meta name="robots" content="noindex,nofollow">
  <meta name="referrer" content="no-referrer">
  <meta name="api-prefix" content="{base}">
  <meta name="icons" content="{base}/assets/icons.svg">
  <meta name="picker-css" content="{base}/assets/picker.css">
  <meta name="server-time" content="{now}">
  {meta}
  <title>{title} - {site}</title>
  <link rel="icon" type="image/webp" href="{base}/assets/world-0.webp">
  <link rel="stylesheet" href="{base}/assets/site.css">
  <script src="{base}/assets/{texts}" defer></script>
  <script src="{base}/assets/site.js" defer></script>
</head>
<body {attributes}>
{body}
</body>
</html>"#,
        now = std::time::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_millis(),
        theme = crate::styles::BACKGROUND,
        title = escape(title),
        site = escape(visit.locale.text("admin.site")),
        language = visit.locale.tag,
        texts = visit.locale.script_name(),
    )
}

/// The choice of language, like that of the player site. `client/start.js` saves
/// it: this site lets no form post by itself.
fn language_menu(base: &str, locale: &Locale) -> String {
    let choices: String = locale::all()
        .iter()
        .map(|choice| {
            let current = if choice.tag == locale.tag {
                r#" aria-current="true""#
            } else {
                ""
            };
            format!(
                r#"<li><button type="button" data-language="{tag}" lang="{tag}"{current}>{name}<small>{tag}</small>{check}</button></li>"#,
                tag = choice.tag,
                name = choice.name,
                check = icon(base, "check"),
            )
        })
        .collect();
    format!(
        r#"<div class="languages" role="group" aria-label="{label}"><details>
  <summary lang="{tag}"><span>{tag}</span><span class="sr-only">{label}: {name}</span>{open}</summary>
  <div class="language-list"><p>{label}</p><ul>{choices}</ul></div>
</details></div>"#,
        label = escape(locale.text("shell.language.label")),
        tag = locale.tag,
        name = locale.name,
        open = icon(base, "chevron"),
    )
}

/// The page for a visitor without an open admin session.
pub(crate) fn outside(visit: &Visit, visitor: Visitor) -> Response {
    let locale = visit.locale;
    let (status, title, body) = match visitor {
        Visitor::SignedOut => (
            StatusCode::UNAUTHORIZED,
            "admin.sign_in.title",
            locale.render(steps::SIGN_IN),
        ),
        Visitor::Between { step, username } => {
            let (title, text, form) = match step {
                Step::EnrolSecondFactor => ("admin.enrol.title", "", steps::ENROL),
                Step::ApproveSecondFactor => ("admin.approve.title", "", steps::APPROVE),
                Step::Confirm => ("admin.confirm.title", steps::CONFIRM_TEXT, steps::CONFIRM),
                Step::Resume => ("admin.confirm.title", "", steps::RESUME),
                Step::Locked => ("admin.locked.title", steps::LOCKED_TEXT, steps::CONFIRM),
            };
            let body = [
                locale.render(text),
                locale.render(form),
                leave(locale, Some(&username)),
            ]
            .concat();
            (StatusCode::FORBIDDEN, title, body)
        }
        Visitor::Refused(refusal) => {
            let (title, reason) = match refusal {
                Refusal::NotStaff => ("admin.not_staff.title", "admin.not_staff.text"),
                Refusal::Address => ("admin.address.title", "admin.address.text"),
            };
            let body = format!(
                "<p>{}</p>{}",
                escape(locale.text(reason)),
                leave(locale, None)
            );
            (StatusCode::FORBIDDEN, title, body)
        }
        Visitor::Unknown | Visitor::Staff(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "admin.unavailable.title",
            locale.render(steps::UNAVAILABLE),
        ),
    };
    let title = locale.text(title);
    let page = format!(
        r##"<a class="skip-link" href="#main">{skip}</a>
<header class="public-header"><span class="brand">{brand}<span>Universus</span><small>{area}</small></span>{languages}</header>
<main id="main" class="public-page" tabindex="-1">
  <div id="notices" class="notices" aria-live="polite"></div>
  <noscript><p class="callout">{needs_script}</p></noscript>
  <p class="callout still-loading" data-still-loading>{still_loading}</p>
  <h1>{title}</h1>
  {body}
</main>
<footer class="site-footer"></footer>"##,
        skip = escape(locale.text("shell.skip")),
        brand = icon(&visit.base, "brand"),
        area = escape(locale.text("admin.area")),
        needs_script = escape(locale.text("admin.needs_script")),
        still_loading = escape(locale.text("admin.still_loading")),
        title = escape(title),
        languages = language_menu(&visit.base, locale),
    );
    let sky = format!(
        r#"<meta name="sky" content="{base}/assets/sky.js" data-surface="{base}/assets/sky-surface.webp" data-band="{base}/assets/sky-band.webp" data-moon="{base}/assets/sky-moon.webp">"#,
        base = visit.base,
    );
    let html = document(
        visit,
        title,
        &sky,
        r#"class="public auth-page admin""#,
        &page,
    );
    (status, Html(html)).into_response()
}

/// Who is signed in, and the way out.
fn leave(locale: &Locale, username: Option<&str>) -> String {
    let who = username.map_or_else(String::new, |name| {
        format!(
            r#"{} <strong dir="auto">{}</strong>. "#,
            escape(locale.text("shell.signed_in_as")),
            escape(name)
        )
    });
    format!(
        r#"<p class="auth-switch">{who}<button type="button" class="link-button" data-sign-out>{}</button></p>"#,
        escape(locale.text("admin.sign_out"))
    )
}

/// A page for staff. `page` is the current entry of the navigation, if any.
pub(crate) fn shell(
    visit: &Visit,
    staff: &Staff,
    page: Option<&AdminPage>,
    title: &str,
    body: &str,
) -> String {
    let (base, locale) = (&visit.base, visit.locale);
    let icon = |name: &str| icon(base, name);
    let link = |entry: &AdminPage| {
        let (class, state) = if page.is_some_and(|page| page.path == entry.path) {
            (" active", r#" aria-current="page""#)
        } else {
            ("", "")
        };
        format!(
            r#"<li><a href="{base}{path}" class="nav-link{class}"{state}>{icon}<span>{title}</span></a></li>"#,
            path = if entry.path == "/" { "" } else { entry.path },
            icon = icon(entry.icon),
            title = escape(entry.title(locale)),
        )
    };
    let nav: String = pages::GROUPS
        .iter()
        .map(|(group, heading)| {
            let links: String = pages::all()
                .filter(|entry| entry.group == *group && entry.is_open_to(staff))
                .map(link)
                .collect();
            if links.is_empty() {
                return String::new();
            }
            format!(
                r#"<p class="nav-heading">{}</p><ul class="nav-group">{links}</ul>"#,
                escape(locale.text(heading))
            )
        })
        .collect();
    let tabs: String = pages::all()
        .filter(|entry| entry.in_tab_bar && entry.is_open_to(staff))
        .take(4)
        .map(link)
        .collect();
    let roles = staff.roles.iter().map(|role| escape(locale.name_of(role)));
    let (before, after) = TEMPLATE
        .split_once("@body")
        .expect("shell has a body marker");
    let before = locale
        .render(before)
        .replace("@base", base)
        .replace("@icon-brand", &icon("brand"))
        .replace("@icon-search", &icon("search"))
        .replace("@icon-lock", &icon("lock"))
        .replace("@icon-user", &icon("account"))
        .replace("@nav", &nav)
        // A guide has its title in its text.
        .replace(
            "@heading",
            &if body.contains("<h1>") {
                String::new()
            } else {
                format!("<h1>{}</h1>", escape(title))
            },
        )
        // Last, so that nothing in it is mistaken for a marker.
        .replace("@roles", &roles.collect::<Vec<_>>().join(", "))
        .replace("@username", &escape(&staff.username));
    let after = locale
        .render(after)
        .replace("@languages", &language_menu(base, locale))
        .replace("@icon-clock", &icon("clock"))
        .replace("@icon-close", &icon("close"))
        .replace("@icon-menu", &icon("menu"))
        .replace("@tabs", &tabs)
        .replace("@nav", &nav);
    document(
        visit,
        title,
        // For scripts that leave out what the API would refuse.
        &format!(
            r#"<meta name="permissions" content="{}">
  <meta name="game-url" content="{}">
  <meta name="session-idle" content="{}">
  <meta name="session-ends" content="{}">"#,
            escape(&staff.permissions.join(" ")),
            escape(visit.game_url.as_deref().unwrap_or_default()),
            staff.times.idle_seconds,
            staff.times.ends_in_seconds,
        ),
        r#"class="app admin""#,
        &[&before, body, &after].concat(),
    )
}

const TEMPLATE: &str = r##"<a class="skip-link" href="#content">{{shell.skip}}</a>
<header class="deck">
  <a class="brand" href="@base">@icon-brand<span>Universus</span><small>{{admin.area}}</small></a>
  <div class="deck-tools">
    <button type="button" id="find-page" class="secondary compact-button" aria-label="{{admin.find}}" aria-haspopup="dialog" aria-keyshortcuts="Control+k Meta+k">@icon-search<span>{{admin.find}}</span><kbd>{{admin.find_shortcut}}</kbd></button>
    <button type="button" class="secondary compact-button" id="lock-button">@icon-lock<span>{{admin.lock}}</span></button>
    <div class="menu">
      <button type="button" class="tool" aria-expanded="false" aria-controls="account-menu" data-popover aria-label="{{shell.nav.account}}">@icon-user</button>
      <div class="popover" id="account-menu" hidden>
        <p class="menu-name"><span class="sr-only">{{shell.signed_in_as}}</span> <span dir="auto">@username</span><small>@roles</small></p>
        <ul><li><a href="@base/security">{{security.title}}</a></li><li><button type="button" data-sign-out>{{admin.sign_out}}</button></li></ul>
      </div>
    </div>
  </div>
</header>
<div class="frame">
  <nav class="rail" aria-label="{{shell.nav.main}}"><div class="rail-links">@nav</div></nav>
  <main id="main">
    <div id="notices" class="notices" aria-live="polite"></div>
    <noscript><p class="callout">{{admin.needs_script}}</p></noscript>
    @heading
    <div id="content" tabindex="-1">
      @body
    </div>
  </main>
</div>
<div class="admin-bottom">
<div class="admin-updating" role="status" hidden>{{admin.live.updating}}</div>
<footer class="site-footer">@languages
  <div class="session-clock" role="timer" aria-live="off" aria-labelledby="session-label" hidden>
    @icon-clock<span id="session-label">{{admin.session.remaining}}</span>
    <time data-session-time dir="ltr"></time>
  </div>
</footer>
<nav class="tab-bar" aria-label="{{shell.nav.quick}}"><ul>@tabs<li><button type="button" class="nav-link" id="menu-button" aria-haspopup="dialog">@icon-menu<span>{{shell.menu}}</span></button></li></ul></nav>
</div>
<dialog id="page-picker" aria-labelledby="finder-title">
  <div class="dialog-heading"><h2 id="finder-title">{{admin.find}}</h2><button class="tool" type="button" data-close aria-label="{{shell.close}}">@icon-close</button></div>
  <input type="search" aria-label="{{admin.find}}" placeholder="{{admin.find_hint}}" autocomplete="off" autofocus>
  <nav aria-label="{{shell.nav.main}}"></nav>
  <p role="status" hidden>{{admin.find_empty}}</p>
</dialog>
<dialog id="menu-dialog" class="sheet" aria-labelledby="menu-title"><div class="dialog-heading"><h2 id="menu-title">{{shell.menu}}</h2><button type="button" class="tool" data-close aria-label="{{shell.close}}">@icon-close</button></div><nav aria-label="{{shell.nav.main}}">@nav</nav></dialog>"##;
