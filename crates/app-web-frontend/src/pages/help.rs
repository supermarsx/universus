//! The guide for players at `/help`, open to everybody. Its texts and numbers
//! are in the crate `game-guide`.
//!
//! A chapter depends on its address and the language only, so that the browser
//! can keep it for reading offline. It never shows who is signed in.

use std::sync::{Arc, LazyLock};

use axum::extract::{Extension, Path};
use axum::http::header::VARY;
use axum::http::{HeaderName, HeaderValue};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use game_guide::site::{self, Book, Frame, Words};
use game_guide::Guide;

use super::{AccessLevel, RouteEntry};
use crate::i18n::{self, Language, Locale};
use crate::layout::{back_button, brand, escape, footer, icon, install_line, Document};
use crate::static_files::url;
use crate::AppState;

const PATH: &str = "/help";
/// Names the copy of a page that may be kept for reading offline.
const OFFLINE_COPY: HeaderName = HeaderName::from_static("x-offline-copy");

pub(crate) const ROUTES: &[RouteEntry] = &[RouteEntry {
    path: PATH,
    title: "Help",
    access: AccessLevel::Public,
    nav_section: None,
    nav_order: 0,
}];

pub(crate) fn routes() -> Router {
    Router::new()
        .route(PATH, get(contents))
        .route("/help/:chapter", get(chapter))
}

/// The guide of a language, and the same as pages for the reading site.
struct Help {
    guide: Guide,
    book: Book,
}

/// In the order of `i18n::all`. The pseudo language has the English texts.
static HELPS: LazyLock<Vec<Help>> = LazyLock::new(|| {
    i18n::all()
        .iter()
        .map(|locale| {
            let tag = game_guide::LANGUAGES
                .into_iter()
                .find(|tag| *tag == locale.tag)
                .unwrap_or("en-US");
            let guide = Guide::new(tag, &|key| locale.known_text(key).map(str::to_string))
                .unwrap_or_else(|wrong| panic!("the guide has mistakes:\n{}", wrong.join("\n")));
            let book = guide.book(
                tag,
                locale.text("help.guide"),
                locale.text("help.lead"),
                locale.text("help.setting"),
                &|path| Some(path.to_string()),
                &crate::objects::guide_url,
            );
            Help { guide, book }
        })
        .collect()
});

fn help(locale: &'static Locale) -> &'static Help {
    let index = i18n::all().iter().position(|it| it.tag == locale.tag);
    &HELPS[index.unwrap_or(0)]
}

fn guide(locale: &'static Locale) -> &'static Guide {
    &help(locale).guide
}

/// Name of the file with everything that the search can find, by language.
fn index_name(tag: &str) -> String {
    format!("guide-{tag}.js")
}

/// The index of the search for each language, for `static_files`.
pub(crate) fn indexes() -> impl Iterator<Item = (String, String)> {
    let place = |id: &str| page_address(id).unwrap_or_default();
    i18n::all()
        .iter()
        .zip(HELPS.iter())
        .map(move |(locale, help)| (index_name(locale.tag), site::index(&help.book, &place)))
}

/// The address of a page of the guide by its id there.
fn page_address(id: &str) -> Option<String> {
    let chapter = id.strip_prefix("player/")?;
    Some(format!("{PATH}/{chapter}"))
}

fn frame(locale: &'static Locale) -> Frame<'static> {
    Frame {
        words: Words {
            contents: locale.text("help.all"),
            on_this_page: locale.text("help.sections"),
            you_are_here: locale.text("help.here"),
            beside: locale.text("help.beside"),
            previous: locale.text("help.previous"),
            next: locale.text("help.next"),
            close: locale.text("shell.close"),
            search: locale.text("help.search"),
            search_hint: locale.text("help.search_hint"),
            loading: locale.text("help.loading"),
            failed: locale.text("help.failed"),
            nothing_found: locale.text("help.nothing_found"),
            results: locale.text("help.results"),
            copy_link: locale.text("help.copy_link"),
            copy_code: locale.text("help.copy_code"),
            copied: locale.text("help.copied"),
        },
        address: &page_address,
        remark: "",
        contents: PATH.to_string(),
        indexes: vec![url(&index_name(locale.tag)).to_string()],
        root: String::new(),
        script: url("guide.js").to_string(),
        icon: &icon,
    }
}

/// The chapter for a page of the game.
fn chapter_for(path: &str) -> Option<&'static str> {
    Some(match path.strip_suffix(".html").unwrap_or(path) {
        "/overview" => "first-steps",
        "/buildings" => "buildings",
        "/research" => "research",
        "/shipyard" => "ships",
        "/defences" => "defences",
        "/missiles" => "defences#missiles",
        "/fleet" => "fleets",
        "/galaxy" => "colonies#positions",
        "/moons" => "moons",
        "/reports" => "battles#report",
        "/simulator" => "battles#simulator",
        "/vacation" => "vacation",
        "/leaderboard" | "/players" => "rankings",
        "/achievements" | "/lobby" => "rankings#achievements",
        "/messages" | "/chat" | "/notifications" | "/announcements" => "messages",
        "/marketplace" => "market",
        "/alliance/depot" => "joint-attacks#depot",
        "/alliance/treasury" => "alliances#treasury",
        "/alliance/wars" | "/alliance/diplomacy" => "alliances#diplomacy",
        "/shop" | "/matrix-shop" | "/funding" => "dark-matter",
        "/account/privacy" | "/support" => "privacy",
        "/account/assistants" => "assistants",
        "/account/2fa" => "account#two-step",
        path if path.starts_with("/alliance") => "alliances",
        path if path.starts_with("/account") => "account",
        _ => return None,
    })
}

/// Leads from a page of the game to the fitting chapter. HTML that depends on
/// the language and the path only.
pub(crate) fn link(locale: &'static Locale, path: &str) -> String {
    let Some(address) = chapter_for(path) else {
        return String::new();
    };
    let chapter = address.split('#').next().unwrap_or_default();
    let title = guide(locale)
        .chapter(chapter)
        .map_or("", |chapter| chapter.text.title.as_str());
    format!(
        r#"<a href="{PATH}/{address}">{}</a>"#,
        escape(&locale.format("help.about", &[("chapter", title)]))
    )
}

/// The list of chapters. The search is in the browser, so nobody here learns
/// what a reader looks for.
async fn contents(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
) -> Response {
    let title = locale.text("page.help");
    let body = frame(locale).contents(&[&help(locale).book], title, "");
    with_copy(locale, document(&state, locale, PATH, title, &body))
}

async fn chapter(
    state: Extension<Arc<AppState>>,
    Language(locale): Language,
    uri: axum::extract::OriginalUri,
    Path(id): Path<String>,
) -> Response {
    let book = &help(locale).book;
    let Some(page) = book.page(&format!("player/{id}")) else {
        return super::errors::not_found_page(state, Language(locale), uri)
            .await
            .into_response();
    };
    let path = format!("{PATH}/{id}");
    let body = frame(locale).page(book, page);
    with_copy(locale, document(&state, locale, &path, &page.title, &body))
}

fn with_copy(locale: &'static Locale, html: String) -> Response {
    let mut response = Html(html).into_response();
    let headers = response.headers_mut();
    headers.insert(VARY, HeaderValue::from_static("Cookie, Accept-Language"));
    let name = format!("help-{}", locale.tag);
    if let Ok(name) = HeaderValue::from_str(&name) {
        headers.insert(OFFLINE_COPY, name);
    }
    response
}

fn document(
    state: &AppState,
    locale: &'static Locale,
    path: &str,
    title: &str,
    contents: &str,
) -> String {
    let header = locale
        .render(
            r##"<a class="skip-link" href="#content">{{shell.skip}}</a>
<header class="public-header">@back@brand<nav aria-label="{{shell.nav.main}}"><a href="/help">{{page.help}}</a><a class="button secondary" href="/overview">{{help.to_game}}</a></nav></header>"##,
        )
        .replace("@back", &back_button(locale))
        .replace("@brand", &brand("/"));
    // The contents are finished HTML and may hold words of a reader.
    let body = format!(
        "{header}\n<main id=\"content\" tabindex=\"-1\">{contents}</main>\n{}",
        footer(locale, path, state.developer_pages, &install_line(locale))
    );
    Document {
        locale,
        title,
        meta: &crate::install::head(state, locale),
        attributes: r#"class="public""#,
        body: &body,
        script: "site.js",
    }
    .render()
}

/// Makes the guides, so that a mistake stops the start and no reader waits.
pub(crate) fn prepare() {
    LazyLock::force(&HELPS);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use game_guide::GROUPS;
    use std::collections::BTreeSet;
    use tower::ServiceExt;

    async fn page(path: &str, cookie: &str) -> (axum::http::response::Parts, String) {
        let request = Request::get(path).header("cookie", cookie);
        let response = test_router()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let (parts, body) = response.into_parts();
        let body = hyper::body::to_bytes(body).await.unwrap();
        (parts, String::from_utf8(body.to_vec()).unwrap())
    }

    fn language(tag: &str) -> String {
        format!("{}={tag}", i18n::COOKIE_NAME)
    }

    fn addresses() -> impl Iterator<Item = String> {
        std::iter::once(PATH.to_string())
            .chain(game_guide::chapters().map(|id| format!("{PATH}/{id}")))
    }

    /// UIX-030: every chapter opens in every language without signing in, and
    /// leads on to the next.
    #[tokio::test]
    async fn every_chapter_opens_in_every_language() {
        for tag in game_guide::LANGUAGES {
            for path in addresses() {
                let (parts, html) = page(&path, &language(tag)).await;
                assert_eq!(parts.status, StatusCode::OK, "{tag} {path}");
                assert!(html.contains(&format!("<html lang=\"{tag}\"")), "{path}");
                assert!(!html.contains("{{") && !html.contains("<p></p>"), "{path}");
                assert!(!html.contains(" style="), "{path}");
                let copy = parts.headers[&OFFLINE_COPY].to_str().unwrap();
                assert_eq!(copy, format!("help-{tag}"));
            }
        }
        let (_, html) = page("/help/battles", "").await;
        assert!(html.contains(r#"rel="prev" href="/help/espionage""#));
        assert!(html.contains(r#"rel="next" href="/help/moons""#));
        let (parts, _) = page("/help/nothing", "").await;
        assert_eq!(parts.status, StatusCode::NOT_FOUND);
        assert!(!parts.headers.contains_key(&OFFLINE_COPY));
    }

    /// UIX-030: every link leads to a page or to a section that exists.
    #[tokio::test]
    async fn every_link_leads_somewhere() {
        let mut ids = std::collections::BTreeMap::new();
        let mut links = BTreeSet::new();
        for path in addresses() {
            let (_, html) = page(&path, "").await;
            let of = |start: &str| -> Vec<String> {
                html.split(start)
                    .skip(1)
                    .map(|rest| rest.split('"').next().unwrap().to_string())
                    .collect()
            };
            for link in of("<a href=\"").into_iter().chain(of("\" href=\"")) {
                links.insert(if link.starts_with('#') {
                    format!("{path}{link}")
                } else {
                    link
                });
            }
            ids.insert(path.clone(), of(" id=\""));
        }
        let pages: BTreeSet<_> = super::super::routes().iter().map(|it| it.path).collect();
        for link in &links {
            if link.starts_with("/static/") || link.starts_with("mailto:") {
                continue;
            }
            let (path, section) = link.split_once('#').unwrap_or((link, ""));
            if !ids.contains_key(path) && !pages.contains(path) {
                // Not a page, but a file of the site, like the manifest.
                assert_eq!(page(path, "").await.0.status, StatusCode::OK, "{link}");
            }
            if !section.is_empty() {
                assert!(ids[path].iter().any(|id| id == section), "{link}");
            }
        }
        assert!(links.len() > 100, "only {} links", links.len());
    }

    #[test]
    fn every_page_of_the_game_leads_to_its_chapter() {
        let guide = guide(i18n::default_locale());
        for entry in super::super::routes() {
            let address = chapter_for(entry.path);
            assert_eq!(
                address.is_some(),
                entry.access == AccessLevel::Authenticated,
                "{}",
                entry.path
            );
            let Some(address) = address else { continue };
            let (id, section) = address.split_once('#').unwrap_or((address, ""));
            let chapter = guide.chapter(id).expect(address);
            assert!(
                section.is_empty() || chapter.text.sections().any(|(id, _)| id == section),
                "{address}"
            );
        }
        assert_eq!(
            link(i18n::default_locale(), "/fleet"),
            r#"<a href="/help/fleets">Help: Fleets and missions</a>"#
        );
    }

    #[tokio::test]
    async fn the_search_has_an_index_of_the_language_and_keeps_nothing() {
        for tag in game_guide::LANGUAGES {
            let (_, html) = page("/help/moons", &language(tag)).await;
            let address = url(&index_name(tag));
            assert!(html.contains(&format!(r#"data-indexes="{address}""#)));
            let (parts, index) = page(address, "").await;
            assert_eq!(parts.status, StatusCode::OK);
            assert!(index.contains(r#"["/help/moons#gate","#), "{tag}");
        }
        // Words in an address, for example from an old link, change nothing.
        let (_, html) = page("/help?q=%3Cscript%3Ex", "").await;
        assert!(html.contains("guide-chapters") && !html.contains("script&gt;x"));
        assert!(!html.contains("<script>x"));
    }

    /// The browser keeps a copy for reading offline (PWA).
    #[tokio::test]
    async fn a_chapter_does_not_know_who_reads_it() {
        let token = generate_token("user-1", "Somebody", "user");
        let cookie = format!("{}={token}", platform_auth::ACCESS_COOKIE);
        for path in ["/help", "/help/fleets"] {
            let (parts, html) = page(path, &cookie).await;
            assert!(!parts.headers.contains_key("set-cookie"));
            assert_eq!(parts.headers["cache-control"], "no-store");
            assert_eq!(parts.headers["vary"], "Cookie, Accept-Language");
            assert!(!html.contains("Somebody"));
        }
    }

    /// The names of the game in Markdown for the repository. Run the test with
    /// `UPDATE_GUIDE=1` to write the files.
    #[test]
    fn the_repository_has_the_guide() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
        let locale = i18n::default_locale();
        let guide = guide(locale);
        let mut files = vec![];
        let mut list = format!(
            "# Player guide\n\n{} The game shows the same chapters in six languages under \"Help\" (`/help`).\n",
            locale.text("help.lead")
        );
        list += "\n![Buildings on Talos, with construction, production rates and free building fields](../images/buildings.webp)\n";
        for ((_, chapters), heading) in GROUPS.iter().zip(&guide.groups) {
            list += &format!("\n## {heading}\n\n");
            for chapter in chapters.iter().filter_map(|id| guide.chapter(id)) {
                list += &format!(
                    "- [{}]({}.md): {}\n",
                    chapter.text.title, chapter.id, chapter.text.summary
                );
            }
        }
        list += "\nThe files are written by the program from `crates/game-guide/text`; a test compares them. Change the texts there.\n";
        files.push(("README.md".to_string(), list));
        for chapter in &guide.chapters {
            let mut text = chapter
                .text
                .markdown(&|target| game_guide::file_address(guide, target));
            if chapter.text.has_settings() {
                text += &format!("\n\\* {}\n", locale.text("help.setting"));
            }
            text += "\n[All chapters](README.md)\n";
            files.push((format!("{}.md", chapter.id), text));
        }
        let mut wrong = Vec::new();
        for (name, text) in &files {
            let path = folder.join("player-guide").join(name);
            if std::env::var_os("UPDATE_GUIDE").is_some() {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, text).unwrap();
            }
            let found = std::fs::read_to_string(&path).unwrap_or_default();
            if found.replace("\r\n", "\n") != *text {
                wrong.push(name.as_str());
            }
        }
        let known = std::fs::read_dir(folder.join("player-guide")).map_or(0, Iterator::count);
        assert_eq!(known, files.len(), "a file too many in docs/player-guide");
        assert!(
            wrong.is_empty(),
            "set UPDATE_GUIDE=1 and run this test again: {wrong:?}"
        );
    }
}
