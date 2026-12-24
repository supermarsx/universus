//! The guides for staff: `docs/moderator-guide`, `docs/admin-guide.md` and
//! `docs/server-admin`, as they were when the program was built. Everybody
//! sees those that belong to their work. The reading site around them is that
//! of the crate `game-guide`, the same as at `/help` on the player site.

use std::sync::LazyLock;

use axum::http::StatusCode;
use game_guide::books::{embedded, Plan, FOR_STAFF, MODERATOR, SERVER};
use game_guide::site::{self, Book, Frame, Words};
use platform_auth::Permission;

use super::{AdminPage, Group};
use crate::layout::icon;
use crate::session::Staff;
use crate::site::Visit;

const PATH: &str = "/guide";

/// `/guide/<page>` is one page of a guide.
pub(crate) const PAGES: &[AdminPage] = &[AdminPage {
    path: PATH,
    title: "admin.guide.title",
    group: Group::Start,
    icon: "info",
    needs: &[],
    in_tab_bar: false,
    body: "",
}];

static BOOKS: LazyLock<Vec<Book>> = LazyLock::new(|| {
    let book = |plan: &&Plan| {
        plan.book(&FOR_STAFF, &embedded)
            .unwrap_or_else(|wrong| panic!("a guide has mistakes:\n{}", wrong.join("\n")))
    };
    FOR_STAFF.iter().map(book).collect()
});

/// One of these is enough. Empty: every staff member.
fn needs(book: &Book) -> &'static [Permission] {
    if book.id == MODERATOR.id {
        &[
            Permission::ReportsRead,
            Permission::UserWarn,
            Permission::UserMute,
            Permission::ContentModerate,
        ]
    } else if book.id == SERVER.id {
        &[Permission::SecurityManage, Permission::ServerMigrations]
    } else {
        &[]
    }
}

fn is_open_to(book: &Book, staff: &Staff) -> bool {
    let needs = needs(book);
    needs.is_empty() || needs.iter().any(|needed| staff.holds(*needed))
}

/// The script and the index of the search for each guide. The addresses in an
/// index have no beginning: it would be the secret address.
pub(crate) fn files() -> impl Iterator<Item = (String, String)> {
    let script = ("guide.js".to_string(), site::SCRIPT.to_string());
    let indexes = BOOKS.iter().map(|book| {
        let index = site::index(book, &|id| id.to_string());
        (index_name(book), index)
    });
    std::iter::once(script).chain(indexes)
}

fn index_name(book: &Book) -> String {
    format!("guide-{}.js", book.id)
}

/// Status, title and contents, or `None` if `path` is no page of a guide.
pub(crate) fn render(visit: &Visit, staff: &Staff) -> Option<(StatusCode, String, String)> {
    let asked = visit.path.strip_prefix(PATH)?;
    let open: Vec<&Book> = BOOKS.iter().filter(|it| is_open_to(it, staff)).collect();
    let (base, locale) = (&visit.base, visit.locale);
    let address = |id: &str| {
        if let Some(chapter) = id.strip_prefix("player") {
            let site = visit.game_url.as_ref()?;
            return Some(format!("{site}/help{chapter}"));
        }
        let known = open.iter().any(|book| book.page(id).is_some());
        known.then(|| format!("{base}{PATH}/{id}"))
    };
    let picture = |name: &str| icon(base, name);
    let frame = Frame {
        words: Words {
            contents: locale.text("admin.guide.all"),
            on_this_page: locale.text("admin.guide.sections"),
            you_are_here: locale.text("admin.guide.here"),
            beside: locale.text("admin.guide.beside"),
            previous: locale.text("admin.guide.previous"),
            next: locale.text("admin.guide.next"),
            close: locale.text("shell.close"),
            search: locale.text("admin.guide.search"),
            search_hint: locale.text("admin.guide.search_hint"),
            loading: locale.text("admin.guide.loading"),
            failed: locale.text("admin.guide.failed"),
            nothing_found: locale.text("admin.guide.nothing_found"),
            results: locale.text("admin.guide.results"),
            copy_link: locale.text("admin.guide.copy_link"),
            copy_code: locale.text("admin.guide.copy_code"),
            copied: locale.text("admin.guide.copied"),
        },
        address: &address,
        remark: locale.text("admin.guide.language"),
        contents: format!("{base}{PATH}"),
        indexes: open
            .iter()
            .map(|book| format!("{base}/assets/{}", index_name(book)))
            .collect(),
        root: format!("{base}{PATH}/"),
        script: format!("{base}/assets/guide.js"),
        icon: &picture,
    };
    if asked.is_empty() {
        let title = locale.text("admin.guide.title");
        let html = frame.contents(&open, title, "");
        return Some((StatusCode::OK, title.to_string(), html));
    }
    let id = asked.strip_prefix('/')?;
    let (book, page) = BOOKS.iter().find_map(|book| Some((book, book.page(id)?)))?;
    if !is_open_to(book, staff) {
        let title = locale.text("admin.forbidden.title").to_string();
        let html = super::message("admin.forbidden.text", visit);
        return Some((StatusCode::FORBIDDEN, title, html));
    }
    Some((StatusCode::OK, page.title.clone(), frame.page(book, page)))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{open, open_in, staff};
    use super::*;

    #[test]
    fn everybody_reads_the_guides_of_their_work() {
        let moderator = staff(&["reports:read"]);
        let finance = staff(&["payments:refund"]);
        let superadmin = staff(&["*"]);
        for (path, for_moderators, for_finance) in [
            ("/guide/moderator-guide/reports", true, false),
            ("/guide/admin-guide", true, true),
            ("/guide/server-admin/install", false, false),
        ] {
            let status = |yes: bool| {
                if yes {
                    StatusCode::OK
                } else {
                    StatusCode::FORBIDDEN
                }
            };
            assert_eq!(open(path, &superadmin).0, StatusCode::OK, "{path}");
            assert_eq!(open(path, &moderator).0, status(for_moderators), "{path}");
            assert_eq!(open(path, &finance).0, status(for_finance), "{path}");
            let list = open("/guide", &finance).1;
            assert_eq!(list.contains(&format!("/slug{path}\"")), for_finance);
            assert_eq!(list.contains("guide-moderator.js"), false);
        }
        for path in ["/guide/nothing", "/guides", "/guide/"] {
            assert_eq!(open(path, &superadmin).0, StatusCode::NOT_FOUND, "{path}");
        }
    }

    #[test]
    fn a_page_of_a_guide_is_complete() {
        for book in BOOKS.iter() {
            for page in book.pages() {
                let (status, html) =
                    open_in("de-DE", &format!("{PATH}/{}", page.id), &staff(&["*"]));
                assert_eq!(status, StatusCode::OK, "{}", page.id);
                assert_eq!(html.matches("<h1").count(), 1, "{}", page.id);
                assert!(!html.contains(site::SCHEME), "{}", page.id);
                assert!(html.contains(r#"<div lang="en-US">"#), "{}", page.id);
                assert!(html.contains("Die Handbücher sind auf Englisch"));
                assert!(!html.contains(" style=") && !html.contains("@footer"));
            }
        }
        // A link to a guide that is closed for somebody is only text.
        let page = open("/guide/admin-guide", &staff(&["payments:refund"])).1;
        assert!(!page.contains(r#"href="/slug/guide/server-admin"#));
    }

    #[test]
    fn the_index_does_not_tell_the_address() {
        for (name, file) in files() {
            assert!(
                !file.contains("/guide/") && !file.contains("localStorage"),
                "{name}"
            );
        }
        let names: Vec<_> = files().map(|(name, _)| name).collect();
        assert_eq!(
            names,
            [
                "guide.js",
                "guide-moderator.js",
                "guide-staff.js",
                "guide-server.js"
            ]
        );
    }
}
