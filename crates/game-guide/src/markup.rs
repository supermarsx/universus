//! The small markup of the guide texts, and what becomes of it.
//!
//! ```text
//! # Title of the chapter
//! > What it is about, for the list of chapters.
//!
//! ## #fuel Heading of a section
//! A paragraph with **strong words** and a [link](fleets#fuel) or [page](/fleet).
//! <recycler> is a name from the game, {loot} a number from its rules.
//! - a list
//! 1. a numbered list
//! ! something to be careful about
//! @ships
//! ```
//!
//! `@ships` stands for a table that the program makes. Each paragraph, list
//! entry and remark is one line. The id after `##` is the same in every
//! language, so that links lead to the same place in all of them.

use crate::Lookup;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Inline {
    Text(String),
    Strong(String),
    Code(String),
    /// The usual value of something the operator can change.
    Setting(String),
    Link {
        target: Target,
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A chapter and a section of it.
    Chapter(String, Option<String>),
    /// A page of the game.
    Page(String),
    /// A document of the repository, for the guide of the staff.
    Document(String),
}

type Line = Vec<Inline>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub(crate) caption: String,
    pub(crate) head: Vec<String>,
    /// The first cell of a row names it.
    pub(crate) rows: Vec<Vec<String>>,
    pub(crate) portraits: Vec<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Block {
    Heading { id: String, text: String },
    Paragraph(Line),
    List { numbered: bool, entries: Vec<Line> },
    Remark(Line),
    Table(Table),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub title: String,
    pub summary: String,
    pub(crate) blocks: Vec<Block>,
}

/// Reads a text and fills in names, numbers and tables. The error lists
/// everything that is wrong with it.
pub(crate) fn read(source: &str, lookup: &Lookup<'_>) -> Result<Text, Vec<String>> {
    let mut wrong = Vec::new();
    let mut title = String::new();
    let mut summary = String::new();
    let mut blocks: Vec<Block> = Vec::new();
    // An empty line ends a list.
    let mut listing = false;
    for (index, line) in source.lines().enumerate() {
        let line = line.trim();
        let mut inline = |text: &str| {
            inline(text, lookup).unwrap_or_else(|error| {
                wrong.push(format!("line {}: {error}", index + 1));
                Vec::new()
            })
        };
        if line.is_empty() {
            listing = false;
            continue;
        }
        if let Some(text) = line.strip_prefix("# ") {
            title = plain(&inline(text));
        } else if let Some(text) = line.strip_prefix("> ") {
            summary = plain(&inline(text));
        } else if let Some(text) = line.strip_prefix("## #") {
            match text.split_once(' ') {
                Some((id, text)) => {
                    let text = plain(&inline(text));
                    blocks.push(Block::Heading {
                        id: id.to_string(),
                        text,
                    });
                }
                None => wrong.push(format!("line {}: a heading without text", index + 1)),
            }
        } else if let Some(text) = line.strip_prefix("! ") {
            let text = inline(text);
            blocks.push(Block::Remark(text));
        } else if let Some(name) = line.strip_prefix('@') {
            match (lookup.table)(name) {
                Some(table) => blocks.push(Block::Table(table)),
                None => wrong.push(format!("line {}: there is no table {name}", index + 1)),
            }
        } else if let Some((numbered, text)) = entry(line) {
            let text = inline(text);
            match blocks.last_mut() {
                Some(Block::List {
                    numbered: same,
                    entries,
                }) if listing && *same == numbered => entries.push(text),
                _ => blocks.push(Block::List {
                    numbered,
                    entries: vec![text],
                }),
            }
            listing = true;
            continue;
        } else {
            let text = inline(line);
            blocks.push(Block::Paragraph(text));
        }
        listing = false;
    }
    if title.is_empty() || summary.is_empty() {
        wrong.push("a title or a summary is missing".to_string());
    }
    if wrong.is_empty() {
        Ok(Text {
            title,
            summary,
            blocks,
        })
    } else {
        Err(wrong)
    }
}

fn entry(line: &str) -> Option<(bool, &str)> {
    if let Some(text) = line.strip_prefix("- ") {
        return Some((false, text));
    }
    let (number, text) = line.split_once(". ")?;
    (!number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())).then_some((true, text))
}

fn inline(text: &str, lookup: &Lookup<'_>) -> Result<Line, String> {
    let mut line = Vec::new();
    let mut words = String::new();
    let mut rest = text;
    let flush = |words: &mut String, line: &mut Line| {
        if !words.is_empty() {
            line.push(Inline::Text(std::mem::take(words)));
        }
    };
    while let Some(at) = rest.find(['*', '[', '<', '{', '`']) {
        words.push_str(&rest[..at]);
        rest = &rest[at..];
        let (open, close) = match rest.as_bytes()[0] {
            b'*' => ("**", "**"),
            b'[' => ("[", "]("),
            b'<' => ("<", ">"),
            b'`' => ("`", "`"),
            _ => ("{", "}"),
        };
        let inner = rest
            .strip_prefix(open)
            .and_then(|after| after.split_once(close))
            .ok_or_else(|| format!("{open} without its end"))?;
        rest = inner.1;
        match open {
            "**" => {
                flush(&mut words, &mut line);
                line.push(Inline::Strong(plain(&inline(inner.0, lookup)?)));
            }
            "`" => {
                flush(&mut words, &mut line);
                line.push(Inline::Code(inner.0.to_string()));
            }
            "[" => {
                flush(&mut words, &mut line);
                let (target, after) = rest
                    .split_once(')')
                    .ok_or_else(|| "a link without its end".to_string())?;
                rest = after;
                line.push(Inline::Link {
                    target: target_of(target),
                    text: plain(&inline(inner.0, lookup)?),
                });
            }
            "<" => words.push_str(
                &(lookup.name)(inner.0).ok_or_else(|| format!("there is no name {}", inner.0))?,
            ),
            _ => {
                let (value, setting) = (lookup.fact)(inner.0)
                    .ok_or_else(|| format!("there is no number {}", inner.0))?;
                if setting {
                    flush(&mut words, &mut line);
                    line.push(Inline::Setting(value));
                } else {
                    words.push_str(&value);
                }
            }
        }
    }
    words.push_str(rest);
    flush(&mut words, &mut line);
    Ok(line)
}

fn target_of(target: &str) -> Target {
    if target.starts_with('/') {
        return Target::Page(target.to_string());
    }
    if target.contains(".md") {
        return Target::Document(target.to_string());
    }
    match target.split_once('#') {
        Some((chapter, section)) => Target::Chapter(chapter.to_string(), Some(section.to_string())),
        None => Target::Chapter(target.to_string(), None),
    }
}

pub(crate) fn plain(line: &[Inline]) -> String {
    line.iter()
        .map(|part| match part {
            Inline::Text(text)
            | Inline::Strong(text)
            | Inline::Code(text)
            | Inline::Setting(text)
            | Inline::Link { text, .. } => text.as_str(),
        })
        .collect()
}

impl Text {
    pub(crate) fn lines(&self) -> impl Iterator<Item = &Line> {
        self.blocks.iter().flat_map(|block| match block {
            Block::Paragraph(line) | Block::Remark(line) => std::slice::from_ref(line).iter(),
            Block::List { entries, .. } => entries.iter(),
            Block::Heading { .. } | Block::Table(_) => [].iter(),
        })
    }

    /// Exact plain text of the player guide, without link targets or markup.
    pub fn passages(&self) -> impl Iterator<Item = String> + '_ {
        self.lines().map(|line| plain(line))
    }

    /// Id and heading of each section.
    pub fn sections(&self) -> impl Iterator<Item = (&str, &str)> {
        self.blocks.iter().filter_map(|block| match block {
            Block::Heading { id, text } => Some((id.as_str(), text.as_str())),
            _ => None,
        })
    }

    /// Where its links lead.
    pub fn targets(&self) -> impl Iterator<Item = &Target> {
        self.lines().flatten().filter_map(|part| match part {
            Inline::Link { target, .. } => Some(target),
            _ => None,
        })
    }

    /// Whether it names the usual value of a setting, which needs a remark.
    pub fn has_settings(&self) -> bool {
        self.lines()
            .flatten()
            .any(|part| matches!(part, Inline::Setting(_)))
    }

    /// HTML of the contents, without the title. `address` gives the address of
    /// a link; a link without one becomes plain text.
    pub fn html(&self, address: &dyn Fn(&Target) -> Option<String>) -> String {
        self.illustrated(address, None)
    }

    pub(crate) fn illustrated(
        &self,
        address: &dyn Fn(&Target) -> Option<String>,
        portrait: Option<&dyn Fn(&str) -> String>,
    ) -> String {
        let line = |line: &Line| -> String {
            line.iter()
                .map(|part| match part {
                    Inline::Text(text) => escape(text),
                    Inline::Strong(text) => format!("<strong>{}</strong>", escape(text)),
                    Inline::Code(text) => format!("<code>{}</code>", escape(text)),
                    Inline::Setting(text) => {
                        format!(r#"<span class="guide-setting">{}*</span>"#, escape(text))
                    }
                    Inline::Link { target, text } => match address(target) {
                        Some(address) => {
                            format!(r#"<a href="{}">{}</a>"#, escape(&address), escape(text))
                        }
                        None => escape(text),
                    },
                })
                .collect()
        };
        self.blocks
            .iter()
            .map(|block| match block {
                Block::Heading { id, text } => {
                    format!(r#"<h2 id="{}">{}</h2>"#, escape(id), escape(text))
                }
                Block::Paragraph(text) => format!("<p>{}</p>", line(text)),
                Block::Remark(text) => {
                    format!(r#"<p class="callout" role="note">{}</p>"#, line(text))
                }
                Block::List { numbered, entries } => {
                    let tag = if *numbered { "ol" } else { "ul" };
                    let entries: String = entries
                        .iter()
                        .map(|entry| format!("<li>{}</li>", line(entry)))
                        .collect();
                    format!("<{tag}>{entries}</{tag}>")
                }
                Block::Table(table) => table.html(portrait),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The same as Markdown, with the title.
    pub fn markdown(&self, address: &dyn Fn(&Target) -> Option<String>) -> String {
        let line = |line: &Line| -> String {
            line.iter()
                .map(|part| match part {
                    Inline::Text(text) => mark(text),
                    Inline::Strong(text) => format!("**{}**", mark(text)),
                    Inline::Code(text) => format!("`{text}`"),
                    Inline::Setting(text) => format!("{}\\*", mark(text)),
                    Inline::Link { target, text } => match address(target) {
                        Some(address) => format!("[{}]({address})", mark(text)),
                        None => mark(text),
                    },
                })
                .collect()
        };
        let mut parts = vec![format!("# {}", mark(&self.title))];
        for block in &self.blocks {
            parts.push(match block {
                Block::Heading { text, .. } => format!("## {}", mark(text)),
                Block::Paragraph(text) => line(text),
                Block::Remark(text) => format!("> {}", line(text)),
                Block::List { numbered, entries } => entries
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| {
                        if *numbered {
                            format!("{}. {}", index + 1, line(entry))
                        } else {
                            format!("- {}", line(entry))
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
                Block::Table(table) => table.markdown(),
            });
        }
        parts.join("\n\n") + "\n"
    }
}

impl Table {
    /// Whether every cell of a column begins with a number.
    fn numbers(&self, column: usize) -> bool {
        self.rows.iter().all(|row| {
            row[column]
                .trim_start_matches(['-', '\u{2212}'])
                .starts_with(|first: char| first.is_ascii_digit())
        })
    }

    fn html(&self, portrait: Option<&dyn Fn(&str) -> String>) -> String {
        let kind = |column| {
            if column > 0 && self.numbers(column) {
                r#" class="number""#
            } else {
                ""
            }
        };
        let kinds: Vec<_> = (0..self.head.len()).map(kind).collect();
        let head: String = self
            .head
            .iter()
            .zip(&kinds)
            .map(|(cell, kind)| format!(r#"<th scope="col"{kind}>{}</th>"#, escape(cell)))
            .collect();
        let rows: String = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let picture = self.portraits.get(i).zip(portrait).map_or_else(String::new, |(key, url)| {
                    format!(r#"<img class="guide-object" src="{}" width="48" height="48" alt="" loading="lazy"> "#, escape(&url(key)))
                });
                let cells: String = row
                    .iter()
                    .enumerate()
                    .map(|(index, cell)| match index {
                        0 => format!(r#"<th scope="row">{picture}{}</th>"#, escape(cell)),
                        _ => format!("<td{}>{}</td>", kinds[index], escape(cell)),
                    })
                    .collect();
                format!("<tr>{cells}</tr>")
            })
            .collect();
        // It scrolls on narrow screens, so the keyboard has to reach it.
        format!(
            r#"<div class="table-scroll guide-table" tabindex="0" role="region" aria-label="{caption}"><table><caption>{caption}</caption><thead><tr>{head}</tr></thead><tbody>{rows}</tbody></table></div>"#,
            caption = escape(&self.caption)
        )
    }

    fn markdown(&self) -> String {
        let row = |cells: &[String]| {
            let cells: Vec<_> = cells.iter().map(|cell| mark(cell)).collect();
            format!("| {} |", cells.join(" | "))
        };
        let mut lines = vec![
            format!("*{}*", mark(&self.caption)),
            String::new(),
            row(&self.head),
        ];
        let columns: Vec<_> = (0..self.head.len())
            .map(|column| match column > 0 && self.numbers(column) {
                true => "---:",
                false => "---",
            })
            .collect();
        lines.push(format!("| {} |", columns.join(" | ")));
        lines.extend(self.rows.iter().enumerate().map(|(i,cells)| {
            let mut line = row(cells);
            if let Some(key) = self.portraits.get(i) {
                line.insert_str(2,&format!(r#"<img src="../../crates/app-web-frontend/static/objects/{key}-128.webp" width="48" height="48" alt=""> "#));
            }
            line
        }));
        lines.join("\n")
    }
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Text that Markdown leaves as it is.
fn mark(text: &str) -> String {
    text.replace('*', "\\*").replace('|', "\\|")
}
