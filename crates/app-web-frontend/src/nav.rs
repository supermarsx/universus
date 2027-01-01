//! Navigation and the shell around signed-in pages: resources, colony
//! switcher, menus and notices. `client/shell.js` fills it with live values.
//!
//! The navigation of player pages never contains the address of the admin
//! site, whoever is signed in. Only admin pages link to each other.

use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, LazyLock};

use axum::extract::{ConnectInfo, Extension, FromRequestParts, OriginalUri};
use axum::http::request::Parts;
use axum::http::HeaderMap;
use axum::response::{Html, IntoResponse, Response};
use axum::Json;
use platform_auth::Claims;
use serde::{Deserialize, Serialize};

use crate::i18n::{page_key, Language, Locale};
use crate::layout::{back_button, brand, escape, icon, install_button, player_footer, Document};
use crate::look;
use crate::pages::{self, page_body_for, AccessLevel, RouteEntry};
use crate::session::client_address;
use crate::{page_changes, staff_view, AppState};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NavigationItem {
    pub path: String,
    pub title: String,
    pub section: String,
    pub active: bool,
}

/// Sections in display order, with the key of their heading.
const SECTIONS: [(&str, &str); 4] = [
    ("game", "shell.section.game"),
    ("social", "shell.section.social"),
    ("shop", "shell.section.shop"),
    ("account", "shell.section.account"),
];

/// Pages in the bar at the bottom of small screens.
const TAB_BAR: [&str; 4] = ["/overview", "/buildings", "/fleet", "/galaxy"];

/// The resources in the bar: name, which is also the icon, and label.
const RESOURCES: [(&str, &str); 5] = [
    ("metal", "shell.resource.metal"),
    ("crystal", "shell.resource.crystal"),
    ("deuterium", "shell.resource.deuterium"),
    ("energy", "shell.resource.energy"),
    ("darkMatter", "shell.resource.dark_matter"),
];

/// Pages that belong in the navigation, in display order.
fn nav_entries() -> &'static [RouteEntry] {
    static ENTRIES: LazyLock<Vec<RouteEntry>> = LazyLock::new(|| {
        let mut entries: Vec<RouteEntry> = Vec::new();
        for entry in pages::routes() {
            // The .html duplicates and second addresses of a page are left out.
            if entry.access == AccessLevel::Authenticated
                && !entry.path.ends_with(".html")
                && !entry.path.starts_with("/alliance/")
                && (!entry.path.starts_with("/account/") || entry.path == "/account/settings")
                && !entries.iter().any(|known| known.title == entry.title)
            {
                entries.push(*entry);
            }
        }
        entries
    });
    &ENTRIES
}

fn is_current(entry: &RouteEntry, path: &str) -> bool {
    if entry.path == "/alliance" {
        return path == "/alliance" || path.starts_with("/alliance/");
    }
    if entry.path == "/account/settings" {
        return pages::account::ROUTES.iter().any(|tab| tab.path == path);
    }
    page_key(entry.path) == page_key(path)
        || pages::routes()
            .iter()
            .any(|other| other.path == path && other.title == entry.title)
}

/// The link that is marked while a page is shown.
pub(crate) fn current_link(path: &str) -> &'static str {
    nav_entries()
        .iter()
        .find(|entry| is_current(entry, path))
        .map_or("", |entry| entry.path)
}

fn nav_icon(path: &str) -> &'static str {
    match path {
        "/overview" => "nav-overview",
        "/buildings" => "nav-buildings",
        "/research" => "nav-research",
        "/shipyard" => "nav-shipyard",
        "/fleet" => "nav-fleet",
        "/galaxy" => "nav-galaxy",
        "/defences" => "nav-defences",
        "/moons" => "nav-moons",
        "/missiles" => "nav-missiles",
        "/reports" => "nav-reports",
        "/simulator" => "nav-simulator",
        "/vacation" => "nav-vacation",
        "/lobby" => "nav-lobby",
        "/leaderboard" => "nav-leaderboard",
        "/messages" => "nav-messages",
        "/notifications" => "nav-notifications",
        "/support" => "nav-support",
        "/announcements" => "nav-announcements",
        "/chat" => "nav-chat",
        "/marketplace" => "nav-marketplace",
        "/achievements" => "nav-achievements",
        "/players" => "nav-players",
        "/alliance" => "nav-alliance",
        "/alliance/dashboard" => "nav-alliance-dashboard",
        "/alliance/treasury" => "nav-alliance-treasury",
        "/alliance/depot" => "nav-alliance-depot",
        "/alliance/wars" => "nav-alliance-wars",
        "/alliance/diplomacy" => "nav-alliance-diplomacy",
        "/alliance/manage" => "nav-alliance-manage",
        "/alliance/find" => "nav-alliance-find",
        "/funding" => "nav-funding",
        "/shop" => "nav-shop",
        "/matrix-shop" => "nav-matrix-shop",
        "/account/settings" => "nav-account-settings",
        "/account/notifications" => "nav-account-notifications",
        "/account/appearance" => "nav-account-appearance",
        "/account/security" => "nav-account-security",
        "/account/2fa" => "nav-account-2fa",
        "/account/password" => "nav-account-password",
        "/account/email" => "nav-account-email",
        "/account/phone" => "nav-account-phone",
        "/account/assistants" => "nav-account-assistants",
        "/account/privacy" => "nav-account-privacy",
        _ => "dot",
    }
}

pub(crate) async fn navigation_handler(
    Language(locale): Language,
    uri: OriginalUri,
) -> Json<Vec<NavigationItem>> {
    let items = nav_entries()
        .iter()
        .map(|entry| NavigationItem {
            active: uri.path() == entry.path,
            path: entry.path.to_string(),
            title: locale.page_title(entry.path).to_string(),
            section: entry.nav_section.unwrap_or("general").to_string(),
        })
        .collect();
    Json(items)
}

pub(crate) async fn template_page(
    title: &'static str,
    section: &'static str,
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
    OriginalUri(uri): OriginalUri,
    Extension(claims): Extension<Claims>,
    visitor: Visitor,
) -> Response {
    let Visitor {
        headers,
        client,
        by_staff,
    } = visitor;
    // Asked for at the same time as the ads; the page is sent before they are here.
    let answers = (!by_staff).then(|| {
        let planet = uri
            .query()
            .and_then(|query| {
                query
                    .split('&')
                    .find_map(|part| part.strip_prefix("planet="))
            })
            .map(str::to_string);
        page_changes::first_answers(&state, &headers, client, uri.path(), planet)
    });
    let ads = pages::ads::PageAds::find(&state, &headers, uri.path(), locale).await;
    let body = page_body_for(title);
    let html = Shell {
        locale,
        developer: state.developer_pages,
        title: locale.page_title(uri.path()),
        view: title,
        section,
        path: uri.path(),
        username: &claims.username,
        admin_links: None,
        // Ads and questions about them stay outside of what a player's CSS
        // can change.
        body: &ads.around(&look::skin(section, &locale.render(&body))),
        sidebar: &ads.sidebar,
        script: "site.js",
    }
    .render()
    // Privacy can open in place from any player page. Keep this operator
    // setting on the persistent shell, outside the shared locale script.
    .replacen(
        r#"<main id="main""#,
        &format!(
            r#"<main id="main" data-backup-days="{}""#,
            state.backup_keep_days
        ),
        1,
    );
    let html = match &answers {
        // Staff share the navigation shell, never player session marks or install metadata.
        None => html.replacen("</head>", &format!(
            r#"<meta name="site-version" content="{}"><meta name="page-changes" content="{}"></head>"#,
            *crate::static_files::VERSION,
            if ads.frames.is_empty() { "on" } else { "off" },
        ), 1),
        Some(_) => html.replacen("</head>", &marks(&state, locale, &claims, &ads), 1),
    };
    let page = match answers {
        None => Html(html).into_response(),
        Some(answers) => page_changes::document(&headers, html, answers),
    };
    // Tells `security.rs` which frames this page may show.
    (Extension(ads.frames), page).into_response()
}

/// What `client/visits.js` needs to know of a document: whose it is, which
/// version of the site made it, and whether other pages may be shown in it.
/// Those would inherit its content policy, so not if that is open for ads. And
/// what makes the site an app, which it is not for staff.
fn marks(state: &AppState, locale: &Locale, claims: &Claims, ads: &pages::ads::PageAds) -> String {
    format!(
        r#"  {}
  <meta name="session-mark" content="{}">
  <meta name="login-mark" content="{}">
  <meta name="site-version" content="{}">
  <meta name="page-changes" content="{}">
  <meta name="mcp-relay" content="{}">
</head>"#,
        crate::install::head(state, locale),
        crate::session::mark(&claims.sub),
        crate::session::mark(claims.sid.as_deref().unwrap_or(&claims.sub)),
        *crate::static_files::VERSION,
        if ads.frames.is_empty() { "on" } else { "off" },
        if state.mcp_gateway_url.is_some() {
            "/mcp"
        } else {
            ""
        },
    )
}

/// Who asks for a page.
pub(crate) struct Visitor {
    headers: HeaderMap,
    client: Option<IpAddr>,
    by_staff: bool,
}

#[axum::async_trait]
impl<S: Send + Sync> FromRequestParts<S> for Visitor {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>().copied();
        let client = match parts.extensions.get::<Arc<AppState>>().cloned() {
            Some(state) => client_address(&state, peer.as_ref(), &parts.headers).await,
            None => None,
        };
        Ok(Self {
            headers: parts.headers.clone(),
            client,
            by_staff: parts.extensions.get::<staff_view::Look>().is_some(),
        })
    }
}

/// The document around every signed-in page, admin pages included.
pub(crate) struct Shell<'a> {
    pub(crate) locale: &'static Locale,
    pub(crate) developer: bool,
    /// Shown title.
    pub(crate) title: &'a str,
    /// Name of the page in the code, the same in every language.
    pub(crate) view: &'a str,
    pub(crate) section: &'a str,
    pub(crate) path: &'a str,
    pub(crate) username: &'a str,
    /// Path and title of the admin pages. Only for admin pages themselves.
    pub(crate) admin_links: Option<Vec<(String, &'static str)>>,
    /// Contents, as HTML.
    pub(crate) body: &'a str,
    /// Beside the contents, as HTML.
    pub(crate) sidebar: &'a str,
    pub(crate) script: &'static str,
}

impl Shell<'_> {
    pub(crate) fn render(&self) -> String {
        let locale = self.locale;
        let is_player_page = self.admin_links.is_none();
        let (rail, menu, tabs) = self.nav_html();
        let resources = if is_player_page {
            self.resources_html()
        } else {
            String::new()
        };
        let colony = if is_player_page {
            locale.render(COLONY_SWITCHER)
        } else {
            String::new()
        };
        let (before, after) = TEMPLATE
            .split_once("@body")
            .expect("shell has a body marker");
        let before = locale
            .render(before)
            .replace("@back", &back_button(locale))
            .replace("@install", &install_button(locale))
            .replace("@brand", &brand("/overview"))
            .replace("@colony", &colony)
            .replace("@resources", &resources)
            .replace("@nav", &rail)
            .replace("@icon-planet", &icon("overview"))
            .replace("@icon-switch", &icon("chevron"))
            .replace("@icon-alerts", &icon("nav-notifications"))
            .replace("@icon-lobby", &icon("nav-lobby"))
            .replace("@icon-user", &icon("nav-players"))
            .replace("@route", &escape(self.path))
            .replace("@head", head_of(self.path))
            .replace("@title", &escape(self.title))
            .replace("@help", &pages::help::link(locale, self.path))
            // Last, so that nothing in it is mistaken for a marker.
            .replace("@username", &escape(self.username));
        let after = locale
            .render(after)
            .replace("@icon-close", &icon("close"))
            .replace("@icon-menu", &icon("menu"))
            .replace("@tabs", &tabs)
            .replace("@nav", &menu)
            .replace("@sidebar", self.sidebar)
            .replace(
                "@footer",
                &player_footer(
                    locale,
                    self.path,
                    self.developer,
                    &if is_player_page {
                        look::own_off_button(locale, self.section, self.path)
                    } else {
                        String::new()
                    },
                ),
            );
        let body = [&before, self.body, &after].concat();
        Document {
            locale,
            title: self.title,
            meta: &format!(
                r#"<meta name="route-title" content="{title}">
  <meta name="route-path" content="{path}">
  <meta name="nav-section" content="{section}">
  {look}"#,
                title = escape(self.view),
                path = escape(self.path),
                section = escape(self.section),
                look = if is_player_page {
                    look::link(self.section)
                } else {
                    String::new()
                },
            ),
            attributes: &format!(
                r#"class="app{kind}" data-page="{view}""#,
                kind = if is_player_page { "" } else { " admin" },
                view = escape(self.view),
            ),
            body: &body,
            script: self.script,
        }
        .render()
    }

    /// Render each link once per request for the rail, menu and mobile tabs.
    /// Only the route list is static. Localized labels and active state stay local.
    fn nav_html(&self) -> (String, String, String) {
        if let Some(links) = &self.admin_links {
            let items: String = links
                .iter()
                .map(|(path, title)| nav_link(path, title, "dot", path == self.path))
                .collect();
            let menu = format!(r#"<ul class="nav-group">{items}</ul>"#);
            return (menu.clone(), menu, String::new());
        }
        let mut tabs = String::new();
        let mut selected = None;
        let mut groups = [const { String::new() }; SECTIONS.len()];
        for entry in nav_entries() {
            let active = is_current(entry, self.path);
            if active && selected.is_none() {
                selected = Some(entry);
            }
            let title = if entry.path == "/players" {
                self.locale.text("shell.my_profile")
            } else {
                self.locale.page_title(entry.path)
            };
            let link = nav_link(entry.path, title, nav_icon(entry.path), active);
            if let Some(index) = SECTIONS
                .iter()
                .position(|(section, _)| entry.nav_section == Some(*section))
            {
                groups[index].push_str(&link);
            }
            if TAB_BAR.contains(&entry.path) {
                tabs.push_str(&link);
            }
        }
        let here = selected
            .and_then(|entry| entry.nav_section)
            .filter(|section| *section != "game")
            .unwrap_or("social");
        let mut rail = String::new();
        let mut menu = String::new();
        let chevron = icon("chevron");
        for ((section, heading), items) in SECTIONS.into_iter().zip(groups) {
            let heading = escape(self.locale.text(heading));
            let list = format!(r#"<ul class="nav-group">{items}</ul>"#);
            let expanded = format!(r#"<p class="nav-heading">{heading}</p>{list}"#);
            menu.push_str(&expanded);
            if section == "game" {
                rail.push_str(&expanded);
            } else {
                let open = if section == here { " open" } else { "" };
                rail.push_str(&format!(
                    r#"<details class="nav-fold"{open}><summary class="nav-heading">{heading}{chevron}</summary>{list}</details>"#
                ));
            }
        }
        (rail, menu, tabs)
    }

    fn resources_html(&self) -> String {
        let cells: String = RESOURCES
            .iter()
            .map(|(name, label)| {
                let storage = if matches!(*name, "energy" | "darkMatter") {
                    ""
                } else {
                    r#"<span class="resource-store" data-store></span><progress max="100" value="0" aria-hidden="true"></progress>"#
                };
                format!(
                    r#"<li class="resource resource-{name}" data-resource="{name}"><button type="button" class="tip-word resource-more" data-tip-live="resource" data-tip-key="{name}" aria-label="{about}"></button>{icon}<span class="resource-label">{label}</span><strong data-amount>&ndash;</strong><small data-rate></small>{storage}</li>"#,
                    about = escape(&self.locale.format("tooltips.about", &[("name", self.locale.text(label))])),
                    icon = icon(name),
                    label = escape(self.locale.text(label)),
                )
            })
            .collect();
        format!(
            r#"<ul class="resource-bar" id="resource-bar" aria-label="{}" aria-busy="true">{cells}</ul>"#,
            escape(self.locale.text("shell.resources"))
        )
    }
}

fn nav_link(path: &str, title: &str, symbol: &str, current: bool) -> String {
    let (class, state) = if current {
        (" active", r#" aria-current="page""#)
    } else {
        ("", "")
    };
    format!(
        r#"<li{visibility}><a href="{path}" class="nav-link{class}"{state}>{icon}<span>{title}</span></a></li>"#,
        visibility = if path == "/funding" {
            " data-funding-menu hidden"
        } else {
            ""
        },
        path = escape(path),
        title = escape(title),
        icon = icon(symbol),
    )
}

const COLONY_SWITCHER: &str = r#"<div class="colony-switcher" id="colony-switcher">
    <button type="button" class="colony-button" aria-expanded="false" aria-controls="colony-panel">
      <span class="globe" data-globe>@icon-planet</span>
      <span class="colony-text"><span class="sr-only">{{shell.colony.switch}}</span><strong data-name dir="auto">{{shell.colony.loading}}</strong><small data-coordinates></small></span>
      @icon-switch
    </button>
    <div class="popover colony-panel" id="colony-panel" hidden><h2>{{shell.colony.list}}</h2><ul data-colonies></ul></div>
  </div>"#;

/// What the header of a page shows (UIX-025): the name of a page with a picture
/// of the planet, or `quiet` where reading comes first. The overview has its own living picture.
pub(crate) fn head_of(path: &str) -> &'static str {
    match path.trim_end_matches(".html") {
        "/alliance/diplomacy" => return "diplomacy",
        "/alliance/treasury" => return "treasury",
        "/alliance/depot" => return "depot",
        "/alliance/wars" => return "wars",
        "/alliance/manage" => return "manage",
        "/alliance/find" => return "find",
        "/funding" => return "shop",
        "/matrix-shop" => return "matrix-shop",
        "/account/notifications" => return "settings-notifications",
        "/account/appearance" => return "settings-appearance",
        "/account/security" => return "settings-security",
        "/account/2fa" => return "settings-2fa",
        "/account/password" => return "settings-password",
        "/account/email" => return "settings-email",
        "/account/phone" => return "settings-phone",
        "/account/assistants" => return "settings-assistants",
        "/account/privacy" => return "settings-privacy",
        "/account/settings" => return "settings",
        _ => {}
    }
    const PICTURED: [&str; 20] = [
        "lobby",
        "buildings",
        "research",
        "shipyard",
        "defences",
        "missiles",
        "fleet",
        "galaxy",
        "moons",
        "reports",
        "simulator",
        "vacation",
        "notifications",
        "announcements",
        "support",
        "alliance",
        "marketplace",
        "achievements",
        "leaderboard",
        "shop",
    ];
    let first = path.trim_start_matches('/').split('/').next().unwrap_or("");
    let page = first.trim_end_matches(".html");
    PICTURED
        .into_iter()
        .find(|known| *known == page)
        .unwrap_or("quiet")
}

const TEMPLATE: &str = r##"<a class="skip-link" href="#content">{{shell.skip}}</a>
<header class="deck">
  @back
  @brand
  @colony
  @resources
  <div class="deck-tools">
    <a class="tool lobby-shortcut" href="/lobby" title="{{page.lobby}}" aria-label="{{page.lobby}}">@icon-lobby</a>
    <a class="tool" href="/notifications" id="alerts-link" aria-label="{{shell.alerts}}">@icon-alerts<span class="badge" data-count hidden></span></a>
    <div class="menu">
      <button type="button" class="tool" aria-expanded="false" aria-controls="account-menu" data-popover aria-label="{{shell.nav.account}}">@icon-user</button>
      <div class="popover" id="account-menu" hidden>
        <p class="menu-name" dir="auto"><span class="sr-only">{{shell.signed_in_as}}</span> @username</p>
        <ul><li><a href="/players">{{shell.my_profile}}</a></li><li class="lobby-mobile"><a href="/lobby">{{page.lobby}}</a></li><li><a href="/account/settings">{{shell.settings}}</a></li><li><a href="/account/security">{{shell.security}}</a></li><li><a href="/account/appearance">{{shell.appearance}}</a></li><li data-funding-menu hidden><a href="/funding">{{page.funding}}</a></li><li hidden>@install</li><li><button type="button" id="logout-button">{{shell.logout}}</button></li></ul>
      </div>
    </div>
  </div>
</header>
<div class="frame">
  <nav class="rail" aria-label="{{shell.nav.main}}"><div class="rail-links">@nav</div></nav>
  <main id="main">
    <div id="notices" class="notices" aria-live="polite"></div>
    <p id="incident-notice" class="callout" role="status" hidden></p>
    <div data-funding-top hidden></div>
    <noscript><p class="callout">{{public.needs_script}}</p></noscript>
    <div class="page-head" data-head="@head"><div class="page-picture"></div><div class="page-words"><h1>@title</h1><p class="page-place"></p><dl class="page-facts"></dl></div><div class="page-action"></div><span id="page-help">@help</span></div>
    <div id="content" data-route="@route" tabindex="-1">
      @body
    </div>
    <div data-funding-bottom hidden></div>
  </main>
  @sidebar
</div>
<div class="player-bottom">
@footer
<nav class="tab-bar" aria-label="{{shell.nav.quick}}"><ul>@tabs<li><button type="button" class="nav-link" id="menu-button" aria-haspopup="dialog">@icon-menu<span>{{shell.menu}}</span></button></li></ul></nav>
</div>
<dialog id="menu-dialog" class="sheet" aria-labelledby="menu-title"><div class="dialog-heading"><h2 id="menu-title">{{shell.menu}}</h2><button type="button" class="tool" data-close aria-label="{{shell.close}}">@icon-close</button></div><nav aria-label="{{shell.nav.main}}">@nav</nav></dialog>"##;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    async fn get(path: &str, token: Option<&str>) -> (StatusCode, String) {
        let mut request = Request::get(path);
        if let Some(token) = token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let response = test_router()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn nav_api_requires_auth() {
        assert_eq!(get("/api/nav", None).await.0, StatusCode::UNAUTHORIZED);
    }

    /// The address of the admin site is a secret. Nothing on a player page may
    /// give it away, not even to an admin.
    #[tokio::test]
    async fn no_player_page_reveals_the_admin_address() {
        let app = test_router();
        let mut paths: Vec<_> = pages::routes().iter().map(|entry| entry.path).collect();
        paths.extend(["/api/nav", "/nowhere", "/health"]);
        for token in [user_token(), admin_token()] {
            for path in &paths {
                let response = app
                    .clone()
                    .oneshot(
                        Request::get(*path)
                            .header("Authorization", format!("Bearer {token}"))
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let headers = format!("{:?}", response.headers());
                let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
                let body = String::from_utf8_lossy(&body).to_lowercase();
                assert!(!body.contains("/admin"), "{path}");
                assert!(!headers.to_lowercase().contains("/admin"), "{path}");
            }
        }
        for script in [&*crate::client::CLIENT_JS, &*crate::client::GALLERY_JS] {
            assert!(!script.to_lowercase().contains("/admin"));
        }
    }

    #[tokio::test]
    async fn nav_api_lists_the_player_pages_once_each() {
        let (status, body) = get("/api/nav", Some(&user_token())).await;
        assert_eq!(status, StatusCode::OK);
        let items: Vec<NavigationItem> = serde_json::from_str(&body).unwrap();
        assert!(items.iter().any(|item| item.section == "game"));
        let mut titles: Vec<_> = items.iter().map(|item| &item.title).collect();
        let count = titles.len();
        titles.sort();
        titles.dedup();
        assert_eq!(titles.len(), count);
    }

    #[tokio::test]
    async fn authenticated_page_has_shell_and_contents() {
        let (status, html) = get("/messages", Some(&user_token())).await;
        assert_eq!(status, StatusCode::OK);
        let (_, bottom) = html.split_once(r#"<div class="player-bottom">"#).unwrap();
        assert_eq!(html.matches(r#"id="link-state""#).count(), 1);
        assert!(bottom.contains(r#"id="link-state""#));
        for part in [
            r#"<header class="deck">"#,
            r#"<nav class="rail""#,
            "<main",
            r#"<div class="player-bottom">"#,
            "<footer",
            r#"<nav class="tab-bar""#,
            r#"id="resource-bar""#,
            r#"id="colony-switcher""#,
            r#"id="notices""#,
            r#"id="incident-notice""#,
            r#"href="/status""#,
            "player1",
            r#"data-view="messages""#,
            r#"href="/messages" class="nav-link active" aria-current="page""#,
        ] {
            assert!(html.contains(part), "{part}");
        }
        assert!(!html.contains("{{"));
    }

    #[tokio::test]
    async fn html_page_has_correct_meta_tags() {
        let (_, html) = get("/research", Some(&user_token())).await;
        assert!(html.contains(r#"name="route-title" content="Research""#));
        assert!(html.contains(r#"name="route-path" content="/research""#));
        assert!(html.contains(r#"name="nav-section" content="game""#));
        assert!(html.contains("<title>Research - Universus</title>"));
        assert!(html.contains(r#"href="/app/manifest/en-US.webmanifest""#));
        assert!(html.contains(r#"name="service-worker" content="on""#));
    }

    /// UIX-025. Every page is in one of the two lists.
    #[test]
    fn main_pages_have_a_picture_and_pages_to_read_are_quiet() {
        let quiet: Vec<_> = pages::routes()
            .iter()
            .filter(|entry| entry.access == pages::AccessLevel::Authenticated)
            .map(|entry| entry.path)
            .filter(|path| !path.ends_with(".html") && !path.starts_with("/account/"))
            .filter(|path| head_of(path) == "quiet")
            .collect();
        assert_eq!(
            quiet,
            [
                "/overview",
                // Reading comes first.
                "/messages",
                "/chat",
                "/players"
            ]
        );
        assert_eq!(head_of("/fleet.html"), "fleet");
        assert_eq!(head_of("/vacation"), "vacation");
        assert_eq!(head_of("/lobby"), "lobby");
        assert_eq!(head_of("/announcements"), "announcements");
        assert_eq!(head_of("/support"), "support");
        assert_eq!(head_of("/alliance/wars"), "wars");
        assert_eq!(head_of("/matrix-shop"), "matrix-shop");
        assert_eq!(head_of("/account/2fa"), "settings-2fa");
    }

    #[test]
    fn a_second_address_marks_its_page_as_current() {
        let current = |path: &str| {
            nav_entries()
                .iter()
                .filter(|entry| is_current(entry, path))
                .map(|entry| entry.path)
                .collect::<Vec<_>>()
        };
        assert_eq!(current("/fleet.html"), ["/fleet"]);
        for entry in pages::social::ROUTES {
            if entry.path.starts_with("/alliance") {
                assert_eq!(current(entry.path), ["/alliance"]);
            }
        }
        for tab in pages::account::ROUTES {
            assert_eq!(current(tab.path), ["/account/settings"]);
        }
    }

    #[test]
    fn names_and_titles_are_escaped_and_never_read_as_markers() {
        let html = Shell {
            locale: i18n::default_locale(),
            developer: false,
            title: "T",
            view: "T",
            section: "game",
            path: "/overview",
            username: "<i>@body{{shell.menu}}",
            admin_links: None,
            body: "<p>@username</p>",
            sidebar: "",
            script: "site.js",
        }
        .render();
        assert_eq!(
            html.matches(r#"href="/overview" class="nav-link active" aria-current="page""#)
                .count(),
            3,
            "rail, menu and mobile tabs must agree"
        );
        assert!(html.contains("&lt;i&gt;@body{{shell.menu}}"));
        assert!(html.contains("<p>@username</p>"));
        assert!(!html.contains("<i>"));
    }

    #[test]
    fn navigation_item_serializes() {
        let item = NavigationItem {
            path: "/overview".to_string(),
            title: "Overview".to_string(),
            section: "game".to_string(),
            active: true,
        };
        let json = serde_json::to_string(&item).unwrap();
        assert!(json.contains("\"active\":true"));
    }
}
