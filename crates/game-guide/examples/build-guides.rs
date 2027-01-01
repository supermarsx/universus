//! Writes all guides as files for any web server, GitHub Pages included:
//!
//! ```text
//! cargo run -p game-guide --example build-guides -- <empty directory>
//! ```
//!
//! They need no server of their own and open from a disk. Nothing comes from
//! another address: no fonts, scripts, pictures or counters. A broken link or a
//! missing page stops the build. `tests/static_site.rs` builds them too.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use game_guide::books::{Plan, DEVELOPER, MODERATOR, SERVER, STAFF};
use game_guide::site::{self, broken_links, Book, Frame, Words};
use game_guide::{Guide, LANGUAGES};

const NAMES: [&str; 6] = [
    "English",
    "Português",
    "Español",
    "Français",
    "Deutsch",
    "Italiano",
];
const PLANS: [&Plan; 4] = [&MODERATOR, &STAFF, &SERVER, &DEVELOPER];
/// Only the files beside a page, and pictures written into the style sheet.
const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; img-src 'self'; base-uri 'none'; form-action 'none'";

type Texts = BTreeMap<String, String>;

#[allow(dead_code)] // The test calls `build` itself.
fn main() {
    let Some(out) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("usage: build-guides <empty directory>");
        std::process::exit(2);
    };
    if out.read_dir().is_ok_and(|mut files| files.next().is_some()) {
        eprintln!("{} is not empty", out.display());
        std::process::exit(2);
    }
    match build(&out) {
        Ok(files) => println!("{files} files in {}", out.display()),
        Err(wrong) => {
            eprintln!("{}", wrong.join("\n"));
            std::process::exit(1);
        }
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The texts of the player site in a language.
fn texts(tag: &str) -> Texts {
    let folder = root().join("crates/app-web-frontend/locales").join(tag);
    let mut texts = Texts::new();
    for file in std::fs::read_dir(folder).expect("locales") {
        let source = std::fs::read_to_string(file.unwrap().path()).unwrap();
        let area: BTreeMap<String, serde_json::Value> = serde_json::from_str(&source).unwrap();
        texts.extend(area.into_iter().filter_map(|(key, value)| match value {
            serde_json::Value::String(text) => Some((key, text)),
            _ => None,
        }));
    }
    texts
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

/// A picture as part of the page, so that it also shows from a disk.
fn icon(name: &str) -> String {
    let icons = include_str!("../../app-web-frontend/static/icons.svg");
    let symbol = icons
        .split(&format!("<symbol id=\"{name}\" "))
        .nth(1)
        .and_then(|rest| rest.split("</symbol>").next())
        .unwrap_or_else(|| panic!("there is no icon {name}"));
    format!("<svg class=\"icon\" aria-hidden=\"true\" focusable=\"false\" {symbol}</svg>")
}

/// Where the page of a guide lies. `tag` is the language of the player guide.
fn file_of(id: &str, tag: &str) -> String {
    match id.strip_prefix("player") {
        Some("") => format!("player/{tag}/index.html"),
        Some(chapter) => format!("player/{tag}{chapter}.html"),
        None => format!("{id}.html"),
    }
}

fn index_of(book: &Book) -> String {
    match book.id.as_str() {
        "player" => format!("search/player-{}.js", book.language),
        id => format!("search/{id}.js"),
    }
}

struct Site {
    out: PathBuf,
    written: BTreeSet<String>,
}

impl Site {
    fn write(&mut self, name: &str, bytes: &[u8]) {
        let path = self.out.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
        assert!(self.written.insert(name.to_string()), "{name} twice");
    }

    /// One page. `books` are those whose places its search finds.
    fn page(
        &mut self,
        name: &str,
        title: &str,
        texts: &Texts,
        tag: &str,
        books: &[&Book],
        draw: &dyn Fn(&Frame) -> String,
    ) {
        let up = "../".repeat(name.matches('/').count());
        let text = |key: &str| texts[key].as_str();
        let address = |id: &str| Some(format!("{up}{}", file_of(id, tag)));
        let is_player = name.starts_with("player/");
        let frame = Frame {
            words: Words {
                contents: text("help.all"),
                on_this_page: text("help.sections"),
                you_are_here: text("help.here"),
                beside: text("help.beside"),
                previous: text("help.previous"),
                next: text("help.next"),
                close: text("shell.close"),
                search: text("help.search"),
                search_hint: text("help.search_hint"),
                loading: text("help.loading"),
                failed: text("help.failed"),
                nothing_found: text("help.nothing_found"),
                results: text("help.results"),
                copy_link: text("help.copy_link"),
                copy_code: text("help.copy_code"),
                copied: text("help.copied"),
            },
            address: &address,
            remark: "",
            contents: if is_player {
                format!("{up}player/{tag}/index.html")
            } else {
                format!("{up}index.html")
            },
            indexes: books
                .iter()
                .map(|book| format!("{up}{}", index_of(book)))
                .collect(),
            root: up.clone(),
            script: format!("{up}guide.js"),
            icon: &icon,
        };
        let mut contents = draw(&frame);
        let example = match name {
            "player/en-US/index.html" => Some((
                "buildings.webp",
                "Buildings on Talos, with construction, production rates and free building fields",
            )),
            "moderator-guide/start.html" => Some((
                "admin-players.webp",
                "The admin Players page with account filters and a sortable list of sample players",
            )),
            _ => None,
        };
        if let Some((file, alt)) = example {
            let image = format!(
                r#"</h1><img class="guide-example" src="{up}{file}" alt="{alt}" width="1440" height="940" loading="lazy">"#
            );
            contents = contents.replacen("</h1>", &image, 1);
        }
        // The same chapter in the other languages.
        let languages = if is_player || name == "index.html" {
            let links: String = LANGUAGES
                .iter()
                .zip(NAMES)
                .map(|(other, language)| {
                    let file = match name.strip_prefix(&format!("player/{tag}/")) {
                        Some(chapter) => format!("{up}player/{other}/{chapter}"),
                        None => format!("player/{other}/index.html"),
                    };
                    let here = if is_player && *other == tag {
                        " aria-current=\"true\""
                    } else {
                        ""
                    };
                    format!("<li><a href=\"{file}\" lang=\"{other}\" hreflang=\"{other}\"{here}>{language}</a></li>")
                })
                .collect();
            let label = if is_player {
                text("shell.language.label").to_string()
            } else {
                format!("{}: {}", text("help.guide"), text("shell.language.label"))
            };
            format!(
                r#"<nav class="languages guide-locales" aria-label="{}"><details><summary lang="{tag}">{}</summary><ul>{links}</ul></details></nav>"#,
                escape(&label),
                escape(
                    NAMES[LANGUAGES
                        .iter()
                        .position(|other| *other == tag)
                        .unwrap_or(0)]
                )
            )
        } else {
            String::new()
        };
        let html = format!(
            r##"<!doctype html>
<html lang="{tag}" dir="ltr">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="{POLICY}">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="color-scheme" content="dark light">
<meta name="referrer" content="no-referrer">
<title>{title} - Universus</title>
<link rel="icon" type="image/webp" href="{up}world-0.webp">
<link rel="stylesheet" href="{up}base.css">
<link rel="stylesheet" href="{up}guide.css">
</head>
<body class="public">
<a class="skip-link" href="#content">{skip}</a>
<header class="public-header"><a class="brand" href="{up}index.html">{brand}<span>Universus</span></a></header>
<main id="content" tabindex="-1">{contents}</main>
<footer class="site-footer">{languages}</footer>
</body>
</html>
"##,
            title = escape(title),
            skip = escape(text("shell.skip")),
            brand = icon("brand"),
        );
        self.write(name, html.as_bytes());
    }
}

/// Writes everything and says how many files there are.
pub fn build(out: &Path) -> Result<usize, Vec<String>> {
    let mut wrong = Vec::new();
    let mut players = Vec::new();
    let portraits = std::cell::RefCell::new(BTreeSet::new());
    for tag in LANGUAGES {
        let texts = texts(tag);
        // Pages of the game are not here, so links to them become text.
        match Guide::new(tag, &|key| texts.get(key).cloned()) {
            Ok(guide) => {
                let text = |key: &str| texts[key].as_str();
                let book = guide.book(
                    tag,
                    text("help.guide"),
                    text("help.lead"),
                    text("help.setting"),
                    &|_| None,
                    &|key| {
                        let file = format!("objects/{key}-128.webp");
                        portraits.borrow_mut().insert(file.clone());
                        format!("../../{file}")
                    },
                );
                players.push((book, texts));
            }
            Err(errors) => wrong.extend(errors),
        }
    }
    let read = |path: &str| std::fs::read_to_string(root().join(path)).ok();
    let mut others = Vec::new();
    for plan in PLANS {
        match plan.book(&PLANS, &read) {
            Ok(book) => others.push(book),
            Err(errors) => wrong.extend(errors),
        }
    }
    if !wrong.is_empty() {
        return Err(wrong);
    }
    let (english, english_texts) = &players[0];
    let books: Vec<&Book> = std::iter::once(english).chain(&others).collect();
    for (player, _) in &players {
        wrong.extend(broken_links(&[player]));
    }
    // A link to the list of chapters names no page.
    wrong.extend(
        broken_links(&books)
            .into_iter()
            .filter(|link| !link.ends_with(": player# does not exist")),
    );
    if !wrong.is_empty() {
        return Err(wrong);
    }

    let mut site = Site {
        out: out.to_path_buf(),
        written: BTreeSet::new(),
    };
    for (book, texts) in &players {
        let tag = &book.language;
        let name = file_of("player", tag);
        site.page(&name, &book.title, texts, tag, &[book], &|frame| {
            frame.contents(&[book], &book.title, "")
        });
        for page in book.pages() {
            let name = file_of(&page.id, tag);
            site.page(&name, &page.title, texts, tag, &[book], &|frame| {
                frame.page(book, page)
            });
        }
        let index = site::index(book, &|id| file_of(id, tag));
        site.write(&index_of(book), index.as_bytes());
    }
    site.page(
        "index.html",
        "Documentation",
        english_texts,
        "en-US",
        &books,
        &|frame| {
            frame.contents(
                &books,
                "Universus documentation",
                r#"<nav class="docs-start" aria-label="Get started">
<a href="player/en-US/index.html">Player guide</a>
<a href="gallery.html">Screenshot gallery</a>
<a href="standalone.html">Quick start</a>
<a href="server-admin/install.html">Host a universe</a>
</nav>
<section class="docs-demo"><h2>Explore a sample universe</h2>
<p>Command eight planets as Vela or open the staff dashboard. These demos simulate selected actions. Some features may fail and reloading resets your changes.</p>
<a href="https://supermarsx.github.io/universus/demo/">Player demo</a>
<a href="https://supermarsx.github.io/universus/demo/admin/">Admin demo</a>
</section>
<p class="guide-remark">Choose a player guide language at the end of this page. Staff and developer guides are in English.</p>"#,
            )
        },
    );
    for book in &others {
        for page in book.pages() {
            let name = file_of(&page.id, "en-US");
            // Its own guide first, so that its places stand higher.
            let mut found: Vec<&Book> = vec![book];
            found.extend(others.iter().filter(|other| other.id != book.id));
            site.page(
                &name,
                &page.title,
                english_texts,
                "en-US",
                &found,
                &|frame| frame.page(book, page),
            );
        }
        let index = site::index(book, &|id| file_of(id, "en-US"));
        site.write(&index_of(book), index.as_bytes());
    }
    let gallery = gallery(&mut site);
    site.page(
        "gallery.html",
        "Screenshot gallery",
        english_texts,
        "en-US",
        &books,
        &|_| gallery.clone(),
    );
    site.write("guide.js", site::SCRIPT.as_bytes());
    site.write("base.css", style().as_bytes());
    site.write(
        "guide.css",
        [site::STYLE, include_str!("../assets/documentation.css")]
            .concat()
            .replace("static:", "")
            .as_bytes(),
    );
    let pictures = root().join("crates/app-web-frontend/static");
    for file in portraits.into_inner() {
        let bytes = std::fs::read(pictures.join(&file)).expect(&file);
        site.write(&file, &bytes);
    }
    for (name, from) in [
        ("archivo.woff2", "fonts/archivo.woff2"),
        // The licence asks to come along with the font.
        ("archivo-license.txt", "fonts/OFL.txt"),
        ("inter.woff2", "fonts/inter.woff2"),
        ("inter-license.txt", "fonts/inter-OFL.txt"),
        ("button-grain.webp", "art/button-grain.webp"),
        ("brushed-metal.webp", "art/brushed-metal.webp"),
        ("horizon.webp", "art/horizon.webp"),
        ("horizon-small.webp", "art/horizon-small.webp"),
        ("world-0.webp", "art/world-0.webp"),
    ] {
        let bytes = std::fs::read(pictures.join(from)).expect(from);
        site.write(name, &bytes);
    }
    // GitHub Pages leaves out nothing then.
    site.write(".nojekyll", b"");
    Ok(site.written.len())
}

// Keep the GitHub gallery and the downloaded site in sync. Accept only the
// local WebP filenames in the gallery, never arbitrary Markdown or HTML.
fn gallery(site: &mut Site) -> String {
    let mut html = String::from(
        r#"<article class="docs-gallery"><h1>Screenshot gallery</h1>
<p>Explore the fictional Aurora universe. Select an image for a full-size view.</p>
<nav class="docs-start"><a href="index.html">Documentation</a>
<a href="player/en-US/index.html">Player guide</a>
<a href="moderator-guide/start.html">Moderator guide</a></nav>"#,
    );
    for section in include_str!("../../../docs/images/README.md")
        .split("\n## ")
        .skip(1)
    {
        let mut items = section.split("\n### ");
        let group = items.next().expect("gallery heading").trim();
        html.push_str(&format!("<h2>{}</h2><div>", escape(group)));
        for item in items {
            let mut lines = item.lines().map(str::trim).filter(|line| !line.is_empty());
            let title = escape(lines.next().expect("gallery title"));
            let caption = escape(lines.next().expect("gallery caption"));
            let (_, image) = lines
                .next()
                .expect("gallery image")
                .split_once("](")
                .expect("image path");
            let file = image.strip_suffix(')').expect("image path");
            let stem = file.strip_suffix(".webp").expect("WebP image");
            assert!(stem.bytes().all(|c| c.is_ascii_lowercase() || c == b'-'));
            let bytes = std::fs::read(root().join("docs/images").join(file)).expect(file);
            site.write(file, &bytes);
            html.push_str(&format!(
                r#"<figure><a href="{file}"><img src="{file}" alt="{title}" width="1440" height="940" loading="lazy"></a>
<figcaption><strong>{title}</strong>{caption}</figcaption></figure>"#
            ));
        }
        html.push_str("</div>");
    }
    html.push_str("</article>");
    html
}

fn style() -> String {
    [
        include_str!("../../app-web-frontend/src/styles/tokens.css"),
        include_str!("../../app-web-frontend/src/styles/base.css"),
        include_str!("../../app-web-frontend/src/styles/shell.css"),
        include_str!("../../app-web-frontend/src/styles/components.css"),
    ]
    .concat()
    .replace("static:", "")
}
