//! The pages, and how to add one.
//!
//! 1. Add an [`AdminPage`] to `PAGES` of the area's file here. `needs` lists
//!    permissions of which one is enough; the page then appears in the
//!    navigation of those who hold one and answers everybody else with 403.
//!    That is for the person only: the admin API checks every request itself.
//! 2. `body` is a template: a key of `locales/en-US/people.json` in double
//!    braces becomes that text, escaped. Put a `data-view="players"` in it.
//! 3. Fill the view from a script in `client/people/`:
//!    `registerView('players', async (root) => {...})`, with
//!    `staffApi('/api/admin/players')` and the shared components.
//!
//! Nothing else is needed: address, session, headers, step-up and the shell
//! are the same for every page.

use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use platform_auth::Permission;

use crate::layout::shell;
use crate::locale::{escape, Locale};
use crate::session::Staff;
use crate::site::Visit;

mod access;
mod audit;
mod commerce;
mod configuration;
pub(crate) mod guide;
mod overview;
mod people;
mod platform;
mod privacy;
mod safety;
mod security;

/// Position in the navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Group {
    Start,
    People,
    Safety,
    Game,
    Business,
    System,
}

/// The groups in display order, with the key of their heading. A group without
/// a page for the person is left out.
pub(crate) const GROUPS: &[(Group, &str)] = &[
    (Group::Start, "admin.group.start"),
    (Group::People, "admin.group.people"),
    (Group::Safety, "admin.group.safety"),
    (Group::Game, "admin.group.game"),
    (Group::Business, "admin.group.business"),
    (Group::System, "admin.group.system"),
];

pub(crate) struct AdminPage {
    /// Below the secret address, for example `/players`.
    pub(crate) path: &'static str,
    /// Key of the title, for the navigation and the page.
    pub(crate) title: &'static str,
    pub(crate) group: Group,
    /// A name from `icons.svg`.
    pub(crate) icon: &'static str,
    /// One of these is enough. Empty: every staff member.
    pub(crate) needs: &'static [Permission],
    /// In the bar at the bottom of phones. The first four count.
    pub(crate) in_tab_bar: bool,
    /// Template of the contents.
    pub(crate) body: &'static str,
}

impl AdminPage {
    pub(crate) fn title(&self, locale: &'static Locale) -> &'static str {
        locale.text(self.title)
    }

    pub(crate) fn is_open_to(&self, staff: &Staff) -> bool {
        self.needs.is_empty() || self.needs.iter().any(|needed| staff.holds(*needed))
    }
}

const AREAS: &[&[AdminPage]] = &[
    overview::PAGES,
    guide::PAGES,
    people::PAGES,
    privacy::PAGES,
    safety::PAGES,
    audit::PAGES,
    configuration::PAGES,
    commerce::PAGES,
    platform::PAGES,
    access::PAGES,
    security::PAGES,
];

pub(crate) fn all() -> impl Iterator<Item = &'static AdminPage> {
    AREAS.iter().copied().flatten()
}

/// Paths of all pages, for tests that visit each of them.
pub fn paths() -> impl Iterator<Item = &'static str> {
    all().map(|page| page.path)
}

/// Answers somebody with an open admin session.
pub(crate) fn render_for(visit: &Visit, staff: &Staff) -> (StatusCode, String) {
    let locale = visit.locale;
    if let Some((status, title, body)) = guide::render(visit, staff) {
        let page = guide::PAGES.first();
        return (status, shell(visit, staff, page, &title, &body));
    }
    let Some(page) = all().find(|page| page.path == visit.path) else {
        let title = locale.text("admin.not_found.title");
        let body = message("admin.not_found.text", visit);
        return (
            StatusCode::NOT_FOUND,
            shell(visit, staff, None, title, &body),
        );
    };
    if !page.is_open_to(staff) {
        let title = locale.text("admin.forbidden.title");
        let body = message("admin.forbidden.text", visit);
        return (
            StatusCode::FORBIDDEN,
            shell(visit, staff, None, title, &body),
        );
    }
    let body = locale.render(page.body);
    (
        StatusCode::OK,
        shell(visit, staff, Some(page), page.title(locale), &body),
    )
}

pub(crate) fn render(visit: &Visit, staff: &Staff) -> Response {
    let (status, html) = render_for(visit, staff);
    (status, Html(html)).into_response()
}

fn message(key: &str, visit: &Visit) -> String {
    let (base, locale) = (&visit.base, visit.locale);
    format!(
        r#"<p>{}</p><p><a class="button secondary" href="{base}">{}</a></p>"#,
        escape(locale.text(key)),
        escape(locale.text("admin.to_overview"))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn staff(permissions: &[&str]) -> Staff {
        Staff {
            username: "<Ada>@body".to_string(),
            roles: vec!["support".to_string()],
            permissions: permissions.iter().map(|name| name.to_string()).collect(),
            times: crate::session::Times {
                idle_seconds: 900,
                ends_in_seconds: 28_800,
            },
        }
    }

    pub(super) fn open(path: &str, staff: &Staff) -> (StatusCode, String) {
        open_in("en-US", path, staff)
    }

    pub(super) fn open_in(language: &str, path: &str, staff: &Staff) -> (StatusCode, String) {
        let visit = Visit {
            locale: crate::locale::find(language).unwrap(),
            base: "/slug".to_string(),
            path: path.to_string(),
            method: axum::http::Method::GET,
            headers: Default::default(),
            client_address: None,
            game_url: None,
        };
        render_for(&visit, staff)
    }

    #[test]
    fn every_page_is_complete_and_has_a_path_of_its_own() {
        let mut paths = std::collections::HashSet::new();
        let icons = include_str!("../../../app-web-frontend/static/icons.svg");
        for page in all() {
            assert!(paths.insert(page.path), "{} twice", page.path);
            assert!(page.path.starts_with('/'));
            for taken in ["/api", "/assets", "/alive"] {
                assert!(!page.path.starts_with(taken), "{}", page.path);
            }
            assert!(icons.contains(&format!(r#"id="{}""#, page.icon)));
            for locale in crate::locale::all() {
                assert!(!page.title(locale).is_empty(), "{}", page.path);
                let (status, html) = open_in(locale.tag, page.path, &staff(&["*"]));
                assert_eq!(status, StatusCode::OK, "{}", page.path);
                assert!(html.contains(&format!(r#"<html lang="{}""#, locale.tag)));
                assert!(html.contains(&format!("/slug/assets/{}", locale.script_name())));
                assert!(!html.contains("{{") && !html.contains(" style="));
                assert!(html.contains("&lt;Ada&gt;@body") && !html.contains("<Ada>"));
                assert!(!html.contains("@footer"));
            }
        }
    }

    #[test]
    fn navigation_and_pages_follow_the_permissions() {
        for page in all().filter(|page| !page.needs.is_empty()) {
            let link = format!(r#"href="/slug{}""#, page.path);
            let (status, html) = open(page.path, &staff(&["nothing"]));
            assert_eq!(status, StatusCode::FORBIDDEN, "{}", page.path);
            assert!(!html.contains(&link), "{}", page.path);
            for needed in page.needs {
                let (status, html) = open(page.path, &staff(&[needed.as_str()]));
                assert_eq!(status, StatusCode::OK, "{}", page.path);
                assert!(html.contains(&link), "{}", page.path);
            }
        }
        assert_eq!(open("/nowhere", &staff(&["*"])).0, StatusCode::NOT_FOUND);
    }
}
