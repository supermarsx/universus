//! The reading site: one layout for the guides of players, moderators, server
//! admins and developers. The player site, the admin site and the static build
//! put it into their own frame, with `STYLE` and `SCRIPT`.
//!
//! Everything can be read without a script. The script adds the search while
//! typing, the drawer on phones, and the buttons that copy.

use crate::markup::escape;

pub const STYLE: &str = include_str!("../assets/guide.css");

/// Shared by the standalone pages and the in-game Help dialog.
pub const READER: &str = concat!(
    "function mountGuide(guide, reader, signal) {\n",
    include_str!("../assets/search.js"),
    include_str!("../assets/guide.js"),
    "}\n"
);

/// For browsers. `search.js` finds and `guide.js` shows.
pub const SCRIPT: &str = concat!(
    "((guide, reader, signal) => {\n'use strict';\n",
    include_str!("../assets/search.js"),
    include_str!("../assets/guide.js"),
    "})(document.querySelector('[data-guide]'));\n"
);

/// Links between the pages of guides carry this and the id of the page until
/// a site gives them their address.
pub const SCHEME: &str = "guide:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// 2 for a chapter's own sections, 3 and more below them.
    pub level: usize,
    pub id: String,
    pub heading: String,
}

/// A place that the search can find: a section, or what stands before the first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    pub section: Option<String>,
    pub heading: String,
    pub text: String,
    /// Words that readers use for it and the page does not say.
    pub more: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// Unique among all guides, for example `player/fleets`.
    pub id: String,
    pub title: String,
    /// What it is about, in a line. May be empty.
    pub summary: String,
    pub html: String,
    /// A remark below the text.
    pub note: Option<String>,
    pub sections: Vec<Section>,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// Empty for pages that need no heading.
    pub title: String,
    pub pages: Vec<Page>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Book {
    pub id: String,
    pub title: String,
    /// What stands above the list of its pages.
    pub lead: String,
    /// The language of its texts.
    pub language: String,
    pub groups: Vec<Group>,
}

/// The words around the texts, in the language of the reader.
#[derive(Debug, Clone, Copy)]
pub struct Words<'a> {
    pub contents: &'a str,
    pub on_this_page: &'a str,
    pub you_are_here: &'a str,
    pub beside: &'a str,
    pub previous: &'a str,
    pub next: &'a str,
    pub close: &'a str,
    pub search: &'a str,
    pub search_hint: &'a str,
    pub loading: &'a str,
    pub failed: &'a str,
    pub nothing_found: &'a str,
    /// With `{count}`.
    pub results: &'a str,
    pub copy_link: &'a str,
    pub copy_code: &'a str,
    pub copied: &'a str,
}

/// What a site gives the layout.
pub struct Frame<'a> {
    pub words: Words<'a>,
    /// The address of a page by its id. `None` if this site does not show it.
    pub address: &'a dyn Fn(&str) -> Option<String>,
    /// A line at the head of every page, for example in which language it is.
    /// May be empty.
    pub remark: &'a str,
    /// The page with the list of chapters.
    pub contents: String,
    /// Addresses of the files made by [`index`].
    pub indexes: Vec<String>,
    /// Stands before the addresses in those files.
    pub root: String,
    /// Address of [`SCRIPT`].
    pub script: String,
    /// The picture of a name in `icons.svg`.
    pub icon: &'a dyn Fn(&str) -> String,
}

impl Book {
    pub fn pages(&self) -> impl Iterator<Item = &Page> {
        self.groups.iter().flat_map(|group| &group.pages)
    }

    pub fn page(&self, id: &str) -> Option<&Page> {
        self.pages().find(|page| page.id == id)
    }
}

impl Page {
    /// Its text, with the addresses of a site. A link to a page that the site
    /// does not have becomes plain text.
    fn text(&self, address: &dyn Fn(&str) -> Option<String>) -> String {
        let mut pieces = self.html.split("<a href=\"guide:");
        let mut html = pieces.next().unwrap_or_default().to_string();
        for piece in pieces {
            let (target, rest) = piece.split_once("\">").unwrap_or((piece, ""));
            let (id, section) = target.split_once('#').unwrap_or((target, ""));
            match address(id) {
                Some(found) => {
                    html.push_str("<a href=\"");
                    html.push_str(&escape(&found));
                    if !section.is_empty() {
                        html.push('#');
                        html.push_str(section);
                    }
                    html.push_str("\">");
                    html.push_str(rest);
                }
                None => html.push_str(&rest.replacen("</a>", "", 1)),
            }
        }
        html
    }

    /// Pages and sections of guides that it links to.
    pub fn links(&self) -> impl Iterator<Item = (&str, &str)> {
        self.html.split("<a href=\"guide:").skip(1).map(|piece| {
            let target = piece.split('"').next().unwrap_or_default();
            target.split_once('#').unwrap_or((target, ""))
        })
    }
}

/// Links to pages or sections that do not exist, among all guides.
pub fn broken_links(books: &[&Book]) -> Vec<String> {
    let mut broken = Vec::new();
    for page in books.iter().flat_map(|book| book.pages()) {
        for (id, section) in page.links() {
            let target = books.iter().find_map(|book| book.page(id));
            let exists = target.is_some_and(|target| {
                section.is_empty() || target.sections.iter().any(|it| it.id == section)
            });
            if !exists {
                broken.push(format!("{}: {id}#{section} does not exist", page.id));
            }
        }
    }
    broken
}

/// The places of a guide for the search in the browser: a script, so that it
/// also loads from a disk. Each row is an address, a title, a heading and text.
pub fn index(book: &Book, address: &dyn Fn(&str) -> String) -> String {
    let mut rows = Vec::new();
    for page in book.pages() {
        for entry in &page.entries {
            let mut place = address(&page.id);
            if let Some(section) = &entry.section {
                place.push('#');
                place.push_str(section);
            }
            let words = entry.text.replace('\u{1}', " ");
            let mut text = words.split_whitespace().collect::<Vec<_>>().join(" ");
            if entry.section.is_none() && !page.summary.is_empty() {
                text = format!("{} {text}", page.summary);
            }
            let heading = match entry.section {
                Some(_) => entry.heading.as_str(),
                None => "",
            };
            let mut row = vec![
                quoted(&place),
                quoted(&page.title),
                quoted(heading),
                quoted(&text),
            ];
            if !entry.more.is_empty() {
                row.push(quoted(&entry.more));
            }
            rows.push(format!("[{}]", row.join(",")));
        }
    }
    format!(
        "(self.guideIndex ||= []).push({{ title: {}, language: {}, rows: [\n{}\n] }});\n",
        quoted(&book.title),
        quoted(&book.language),
        rows.join(",\n")
    )
}

/// A string for a script. `<` cannot end a script element in it.
fn quoted(text: &str) -> String {
    let mut quoted = String::from("\"");
    for letter in text.chars() {
        match letter {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '<' => quoted.push_str("\\u003c"),
            '\u{2028}' => quoted.push_str("\\u2028"),
            '\u{2029}' => quoted.push_str("\\u2029"),
            letter if letter.is_control() => {
                quoted.push_str(&format!("\\u{:04x}", u32::from(letter)));
            }
            letter => quoted.push(letter),
        }
    }
    quoted.push('"');
    quoted
}

impl Frame<'_> {
    fn of(&self, page: &Page) -> String {
        (self.address)(&page.id).unwrap_or_default()
    }

    /// A page with everything around it. `before` is HTML above the title.
    pub fn page(&self, book: &Book, page: &Page) -> String {
        let words = &self.words;
        let pages: Vec<&Page> = book.pages().collect();
        let at = pages.iter().position(|it| it.id == page.id);
        let beside = |step: isize, rel: &str, word: &str| {
            let target = at
                .and_then(|at| at.checked_add_signed(step))
                .and_then(|at| pages.get(at));
            target.map_or_else(String::new, |target| {
                format!(
                    r#"<a rel="{rel}" href="{}"><small>{}</small> {}</a>"#,
                    escape(&self.of(target)),
                    escape(word),
                    escape(&target.title)
                )
            })
        };
        let group = book
            .groups
            .iter()
            .find(|group| group.pages.iter().any(|it| it.id == page.id));
        let group = group.filter(|group| !group.title.is_empty());
        let group = group.map_or_else(String::new, |group| {
            format!("<li>{}</li>", escape(&group.title))
        });
        let summary = if page.summary.is_empty() {
            String::new()
        } else {
            format!(r#"<p class="guide-lead">{}</p>"#, escape(&page.summary))
        };
        let note = page.note.as_ref().map_or_else(String::new, |note| {
            format!(r#"<p class="guide-note">{}</p>"#, escape(note))
        });
        let article = format!(
            r#"<nav class="guide-crumbs" aria-label="{here}"><ol><li><a href="{contents}">{book}</a></li>{group}</ol></nav>
<div lang="{language}"><h1>{title}</h1>
{summary}
<div class="guide-text">
{text}
</div>
{note}</div>
<nav class="guide-beside" aria-label="{beside}">{before}{after}</nav>"#,
            here = escape(words.you_are_here),
            contents = escape(&self.contents),
            book = escape(&book.title),
            language = escape(&book.language),
            title = escape(&page.title),
            text = page.text(self.address),
            beside = escape(words.beside),
            before = beside(-1, "prev", words.previous),
            after = beside(1, "next", words.next),
        );
        self.around(&[book], Some(page), &article)
    }

    /// The list of everything in some guides. `more` is HTML below the title.
    pub fn contents(&self, books: &[&Book], title: &str, more: &str) -> String {
        let one = books.len() == 1;
        let books_html: String = books
            .iter()
            .map(|book| {
                let level = if one { 2 } else { 3 };
                let groups: String = book
                    .groups
                    .iter()
                    .map(|group| {
                        let pages: String = group
                            .pages
                            .iter()
                            .map(|page| {
                                format!(
                                    r#"<li><a href="{}">{}</a>{}</li>"#,
                                    escape(&self.of(page)),
                                    escape(&page.title),
                                    if page.summary.is_empty() {
                                        String::new()
                                    } else {
                                        format!("<p>{}</p>", escape(&page.summary))
                                    }
                                )
                            })
                            .collect();
                        let title = if group.title.is_empty() {
                            String::new()
                        } else {
                            format!("<h{level}>{}</h{level}>", escape(&group.title))
                        };
                        format!("<section>{title}<ul>{pages}</ul></section>")
                    })
                    .collect();
                let head = if one {
                    format!(r#"<p class="guide-lead">{}</p>"#, escape(&book.lead))
                } else {
                    format!(
                        r#"<h2>{}</h2><p class="guide-lead">{}</p>"#,
                        escape(&book.title),
                        escape(&book.lead)
                    )
                };
                format!(
                    r#"<div lang="{}">{head}<div class="guide-chapters">{groups}</div></div>"#,
                    escape(&book.language)
                )
            })
            .collect();
        let article = format!("<h1>{}</h1>{more}{books_html}", escape(title));
        self.around(books, None, &article)
    }

    /// The sidebar, the list of sections and the search around an article.
    fn around(&self, books: &[&Book], page: Option<&Page>, article: &str) -> String {
        let words = &self.words;
        let sections: Vec<_> = page
            .into_iter()
            .flat_map(|page| &page.sections)
            .filter(|section| section.level <= 3)
            .collect();
        let language = books.first().map_or("", |book| book.language.as_str());
        let here = if sections.len() < 2 {
            String::new()
        } else {
            let sections: String = sections
                .iter()
                .map(|section| {
                    format!(
                        r##"<li class="level-{}"><a href="#{}">{}</a></li>"##,
                        section.level,
                        escape(&section.id),
                        escape(&section.heading)
                    )
                })
                .collect();
            format!(
                r#"<nav class="guide-here" aria-label="{label}"><p aria-hidden="true">{label}</p><ul lang="{language}">{sections}</ul></nav>"#,
                label = escape(words.on_this_page),
            )
        };
        format!(
            r##"<div class="guide" data-guide data-indexes="{indexes}" data-root="{root}" data-copy-link="{copy_link}" data-copy-code="{copy_code}" data-copied="{copied}" data-results="{results}" data-nothing="{nothing}" data-loading="{loading}" data-failed="{failed}">
<div class="guide-bar"><a class="button secondary" href="#guide-side" data-guide-menu>{menu}<span>{contents}</span></a><a class="button secondary guide-find" href="{list}" data-guide-find>{find}<span>{search}</span><kbd aria-hidden="true">/</kbd></a></div>
<div class="guide-article">{remark}{article}</div>
{here}
<nav class="guide-side" id="guide-side" aria-label="{contents}" tabindex="-1">{side}</nav>
<dialog class="guide-search" data-guide-search aria-labelledby="guide-search-label">
<div class="dialog-heading"><label id="guide-search-label" for="guide-words">{search}</label><button type="button" class="tool" data-guide-close aria-label="{close}">{cross}</button></div>
<input id="guide-words" type="search" maxlength="80" autocomplete="off" autocapitalize="none" spellcheck="false" role="combobox" aria-expanded="false" aria-autocomplete="list" aria-controls="guide-results" aria-describedby="guide-search-hint">
<p class="field-hint" id="guide-search-hint">{hint}</p>
<p class="guide-count" role="status"></p>
<div class="guide-results" id="guide-results" role="listbox" aria-label="{search}"></div>
</dialog>
<p class="sr-only" role="status" data-guide-said></p>
<script src="{script}" defer></script>
</div>"##,
            remark = if self.remark.is_empty() {
                String::new()
            } else {
                format!(r#"<p class="guide-remark">{}</p>"#, escape(self.remark))
            },
            indexes = escape(&self.indexes.join(" ")),
            root = escape(&self.root),
            copy_link = escape(words.copy_link),
            copy_code = escape(words.copy_code),
            copied = escape(words.copied),
            results = escape(words.results),
            nothing = escape(words.nothing_found),
            loading = escape(words.loading),
            failed = escape(words.failed),
            menu = (self.icon)("menu"),
            find = (self.icon)("search"),
            cross = (self.icon)("close"),
            contents = escape(words.contents),
            list = escape(&self.contents),
            search = escape(words.search),
            close = escape(words.close),
            hint = escape(words.search_hint),
            side = self.side(books, page),
            script = escape(&self.script),
        )
    }

    /// All pages. Groups fold; the one with the page is open.
    fn side(&self, books: &[&Book], page: Option<&Page>) -> String {
        let is_here = |it: &Page| page.is_some_and(|page| page.id == it.id);
        let home = format!(
            r#"<p class="guide-home"><a href="{}"{}>{}</a></p>"#,
            escape(&self.contents),
            if page.is_none() {
                r#" aria-current="page""#
            } else {
                ""
            },
            escape(match books {
                [book] => &book.title,
                _ => self.words.contents,
            }),
        );
        let mut html = home;
        for book in books {
            html.push_str(&format!("<div lang=\"{}\">", escape(&book.language)));
            if books.len() > 1 {
                html.push_str(&format!(
                    r#"<p class="guide-book">{}</p>"#,
                    escape(&book.title)
                ));
            }
            for group in &book.groups {
                let pages: String = group
                    .pages
                    .iter()
                    .map(|it| {
                        format!(
                            r#"<li><a href="{}"{}>{}</a></li>"#,
                            escape(&self.of(it)),
                            if is_here(it) {
                                r#" aria-current="page""#
                            } else {
                                ""
                            },
                            escape(&it.title)
                        )
                    })
                    .collect();
                if group.title.is_empty() {
                    html.push_str(&format!("<ul>{pages}</ul>"));
                    continue;
                }
                let open = page.is_none() || group.pages.iter().any(is_here);
                html.push_str(&format!(
                    "<details{}><summary>{}</summary><ul>{pages}</ul></details>",
                    if open { " open" } else { "" },
                    escape(&group.title)
                ));
            }
            html.push_str("</div>");
        }
        html
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(id: &str, html: &str) -> Page {
        Page {
            id: id.to_string(),
            title: format!("Title <{id}>"),
            summary: String::new(),
            html: html.to_string(),
            note: None,
            sections: ["one", "two"]
                .map(|id| Section {
                    level: 2,
                    id: id.to_string(),
                    heading: id.to_string(),
                })
                .into(),
            entries: vec![Entry {
                text: "</script>\u{1}\"x\" \\ \u{2028}".to_string(),
                ..Entry::default()
            }],
        }
    }

    fn book() -> Book {
        Book {
            id: "b".to_string(),
            title: "Book".to_string(),
            lead: "Lead".to_string(),
            language: "en-US".to_string(),
            groups: vec![Group {
                title: "Group".to_string(),
                pages: vec![
                    page("a", r#"<p><a href="guide:b#two">to b</a></p>"#),
                    page(
                        "b",
                        r#"<p><a href="guide:c">to c</a>, <a href="guide:a#no">a</a></p>"#,
                    ),
                ],
            }],
        }
    }

    #[test]
    fn links_get_the_addresses_of_the_site() {
        let book = book();
        let address = |id: &str| (id != "c").then(|| format!("/x/{id}.html"));
        let text = |id| book.page(id).unwrap().text(&address);
        assert_eq!(text("a"), r#"<p><a href="/x/b.html#two">to b</a></p>"#);
        assert_eq!(text("b"), r#"<p>to c, <a href="/x/a.html#no">a</a></p>"#);
        assert_eq!(
            broken_links(&[&book]),
            ["b: c# does not exist", "b: a#no does not exist"]
        );
    }

    #[test]
    fn a_page_knows_where_it_stands() {
        let book = book();
        let words = Words {
            contents: "Contents",
            on_this_page: "On this page",
            you_are_here: "You are here",
            beside: "Beside",
            previous: "Previous",
            next: "Next",
            close: "Close",
            search: "Search",
            search_hint: "Hint",
            loading: "Loading",
            failed: "Failed",
            nothing_found: "Nothing",
            results: "Results: {count}",
            copy_link: "Copy link",
            copy_code: "Copy",
            copied: "Copied",
        };
        let frame = Frame {
            words,
            address: &|id| Some(format!("/x/{id}")),
            remark: "In <English>",
            contents: "/x".to_string(),
            indexes: vec!["/i.js".to_string()],
            root: String::new(),
            script: "/s.js".to_string(),
            icon: &|name| format!("<{name}>"),
        };
        let html = frame.page(&book, book.page("a").unwrap());
        assert!(html.contains(r#"<a href="/x/a" aria-current="page">Title &lt;a&gt;</a>"#));
        assert!(html.contains(r#"<a rel="next" href="/x/b">"#) && !html.contains(r#"rel="prev""#));
        assert!(html.contains("<details open><summary>Group</summary>"));
        assert!(html.contains(r##"<li class="level-2"><a href="#one">one</a></li>"##));
        assert!(html.contains("In &lt;English&gt;"));
        assert!(!html.contains(SCHEME));
        let html = frame.contents(&[&book], "All", "");
        assert!(html.contains("<h1>All</h1>") && html.contains("<h2>Group</h2>"));
    }

    #[test]
    fn nothing_in_an_index_ends_its_script() {
        let index = index(&book(), &|id| id.to_string());
        assert!(!index.contains('<') && !index.contains('\u{2028}'));
        assert!(index.contains(r#"["a","Title \u003ca>","","\u003c/script> \"x\" \\"]"#));
    }
}
