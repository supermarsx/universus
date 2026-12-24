//! Reads the Markdown that the documents of the repository use, and nothing
//! more: headings, paragraphs, lists, tables, notes, code, links. What it does
//! not know is a mistake that stops the build of the reading site, never a
//! page that looks odd.

use std::collections::HashMap;

use crate::markup::escape;
use crate::site::{Entry, Page, Section};

/// A page from the Markdown in `source`. `link` turns the target of a link into
/// an address. The error lists everything that is wrong.
pub fn page(
    id: &str,
    summary: &str,
    source: &str,
    link: &dyn Fn(&str) -> Result<String, String>,
) -> Result<Page, Vec<String>> {
    let mut reader = Reader {
        link,
        wrong: Vec::new(),
        title: String::new(),
        sections: Vec::new(),
        entries: vec![Entry::default()],
        ids: HashMap::new(),
    };
    let lines: Vec<&str> = source.lines().map(str::trim_end).collect();
    let html = reader.blocks(&lines);
    if reader.title.is_empty() {
        reader.wrong.push("a title is missing".to_string());
    }
    if !reader.wrong.is_empty() {
        let wrong = reader.wrong.iter();
        return Err(wrong.map(|wrong| format!("{id}: {wrong}")).collect());
    }
    reader.entries[0].heading = reader.title.clone();
    Ok(Page {
        id: id.to_string(),
        title: reader.title,
        summary: summary.to_string(),
        html,
        note: None,
        sections: reader.sections,
        entries: reader.entries,
    })
}

struct Reader<'a> {
    link: &'a dyn Fn(&str) -> Result<String, String>,
    wrong: Vec<String>,
    title: String,
    sections: Vec<Section>,
    entries: Vec<Entry>,
    /// How often an id was used, because GitHub numbers repeated ones.
    ids: HashMap<String, usize>,
}

/// The rest of a list entry after its mark, and the width of the mark.
fn entry(line: &str) -> Option<(bool, usize, &str)> {
    if let Some(rest) = line.strip_prefix("- ").or(line.strip_prefix("* ")) {
        return Some((false, 2, rest));
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let rest = line[digits..].strip_prefix(". ")?;
    (digits > 0).then_some((true, digits + 2, rest))
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|byte| *byte == b'#').count();
    let text = line[level..].strip_prefix(' ')?;
    (1..=6).contains(&level).then_some((level, text.trim()))
}

/// Whether a paragraph ends before this line.
fn begins_a_block(line: &str) -> bool {
    line.is_empty()
        || heading(line).is_some()
        || entry(line).is_some()
        || ["```", ">", "|", "<!--"]
            .iter()
            .any(|start| line.starts_with(start))
}

/// The cells of a row. A `|` in code or after `\` divides nothing.
fn cells(row: &str) -> Vec<String> {
    let row = row.trim().trim_start_matches('|');
    let row = row.strip_suffix('|').unwrap_or(row);
    let mut cells = vec![String::new()];
    let mut escaped = false;
    for letter in row.chars() {
        let cell = cells.last_mut().expect("a cell");
        match letter {
            '|' if escaped => {
                cell.pop();
                cell.push('|');
            }
            '|' => cells.push(String::new()),
            _ => cell.push(letter),
        }
        escaped = letter == '\\' && !escaped;
    }
    cells.iter().map(|cell| cell.trim().to_string()).collect()
}

/// Ends of inline marks that are looked for as they stand.
const PUNCTUATION: &str = "\\`*_{}[]()#+-.!|<>~";

impl Reader<'_> {
    fn blocks(&mut self, lines: &[&str]) -> String {
        let mut html = String::new();
        let mut at = 0;
        while at < lines.len() {
            let line = lines[at];
            if line.trim().is_empty() {
                at += 1;
            } else if line.starts_with("<!--") {
                let end = lines[at..].iter().position(|line| line.contains("-->"));
                at += end.map_or(lines.len(), |end| end + 1);
            } else if let Some(language) = line.strip_prefix("```") {
                let body = &lines[at + 1..];
                let Some(end) = body.iter().position(|line| line.trim() == "```") else {
                    self.wrong.push("code without its end".to_string());
                    return html;
                };
                html.push_str(&self.code(language.trim(), &body[..end]));
                at += end + 2;
            } else if let Some((level, text)) = heading(line) {
                html.push_str(&self.heading(level, text));
                at += 1;
            } else if ["---", "***"].contains(&line) {
                html.push_str("<hr>\n");
                at += 1;
            } else if line.starts_with('>') {
                let end = run(&lines[at..], |line| line.starts_with('>'));
                let inner: Vec<&str> = lines[at..at + end]
                    .iter()
                    .map(|line| line[1..].strip_prefix(' ').unwrap_or(&line[1..]))
                    .collect();
                let inner = self.blocks(&inner);
                html.push_str(&format!(
                    "<div class=\"callout\" role=\"note\">\n{inner}</div>\n"
                ));
                at += end;
            } else if line.starts_with('|') {
                let end = run(&lines[at..], |line| line.starts_with('|'));
                html.push_str(&self.table(&lines[at..at + end]));
                at += end;
            } else if entry(line).is_some() {
                let (list, end) = self.list(&lines[at..]);
                html.push_str(&list);
                at += end;
            } else {
                let end = 1 + run(&lines[at + 1..], |line| !begins_a_block(line));
                let text = self.inline(&lines[at..at + end].join("\n"));
                html.push_str(&format!("<p>{text}</p>\n"));
                self.word_end();
                at += end;
            }
        }
        html
    }

    /// A list and the number of its lines. Lines that are indented like the
    /// text of an entry belong to it.
    fn list(&mut self, lines: &[&str]) -> (String, usize) {
        let numbered = entry(lines[0]).is_some_and(|(numbered, ..)| numbered);
        let first = lines[0].split('.').next().unwrap_or_default();
        let mut html = match first.parse::<u32>() {
            Ok(number) if numbered && number != 1 => format!("<ol start=\"{number}\">\n"),
            _ if numbered => "<ol>\n".to_string(),
            _ => "<ul>\n".to_string(),
        };
        let mut at = 0;
        while at < lines.len() {
            let Some((same, width, text)) = entry(lines[at]) else {
                break;
            };
            if same != numbered {
                break;
            }
            let mut inner = vec![text];
            at += 1;
            while at < lines.len() {
                let line = lines[at];
                if line.is_empty() {
                    // Belongs to the entry only if more of it follows.
                    let more = lines[at..].iter().find(|line| !line.is_empty());
                    if more.is_none_or(|line| indent(line) < width.min(3)) {
                        break;
                    }
                    inner.push("");
                } else if indent(line) > 0 {
                    inner.push(&line[indent(line).min(width)..]);
                } else if inner.last() != Some(&"") && !begins_a_block(line) {
                    inner.push(line);
                } else {
                    break;
                }
                at += 1;
            }
            let body = self.blocks(&inner);
            // One paragraph needs no box of its own.
            let body = match body.trim_end().strip_prefix("<p>") {
                Some(rest) if rest.matches("<p>").count() == 0 => rest.replacen("</p>", "", 1),
                _ => body,
            };
            html.push_str(&format!("<li>{}</li>\n", body.trim_end()));
            // An empty line between entries keeps one list.
            let next = lines[at..].iter().position(|line| !line.is_empty());
            if next.is_some_and(|next| entry(lines[at + next]).is_some_and(|it| it.0 == numbered)) {
                at += next.unwrap_or(0);
            }
        }
        html.push_str(if numbered { "</ol>\n" } else { "</ul>\n" });
        (html, at)
    }

    fn heading(&mut self, level: usize, text: &str) -> String {
        let html = self.inline(text);
        let words = self.last_words(text);
        if level == 1 {
            if !self.title.is_empty() {
                self.wrong.push(format!("a second title: {text}"));
            }
            self.title = words;
            return String::new();
        }
        let base = crate::heading_id(&words);
        let used = self.ids.entry(base.clone()).or_insert(0);
        let id = match *used {
            0 => base.clone(),
            count => format!("{base}-{count}"),
        };
        *used += 1;
        self.sections.push(Section {
            level,
            id: id.clone(),
            heading: words.clone(),
        });
        self.entries.push(Entry {
            section: Some(id.clone()),
            heading: words,
            ..Entry::default()
        });
        format!("<h{level} id=\"{}\">{html}</h{level}>\n", escape(&id))
    }

    /// Takes back what a heading added to the text of the section before it.
    fn last_words(&mut self, source: &str) -> String {
        let text = &mut self.entries.last_mut().expect("the first entry").text;
        let start = text.rfind('\u{1}').map_or(0, |at| at + 1);
        let words = text[start..].to_string();
        text.truncate(start);
        if words.is_empty() {
            self.wrong
                .push(format!("a heading without words: {source}"));
        }
        words
    }

    fn word_end(&mut self) {
        // Marks where a block ends. The index makes a space of it.
        self.add("\u{1}");
    }

    fn add(&mut self, words: &str) {
        let text = &mut self.entries.last_mut().expect("the first entry").text;
        text.push_str(words);
    }

    fn code(&mut self, language: &str, lines: &[&str]) -> String {
        let code = lines.join("\n");
        self.add(&code);
        self.word_end();
        let class = if language.is_empty() {
            String::new()
        } else {
            format!(" class=\"language-{}\"", escape(language))
        };
        // Long lines scroll, so the keyboard has to reach it.
        format!(
            "<div class=\"guide-code\"><pre tabindex=\"0\"><code{class}>{}</code></pre></div>\n",
            escape(&code)
        )
    }

    fn table(&mut self, rows: &[&str]) -> String {
        let head = cells(rows[0]);
        let divider = rows.get(1).map(|row| cells(row)).unwrap_or_default();
        if divider.len() != head.len() || !divider.iter().all(|cell| cell.contains("---")) {
            self.wrong
                .push(format!("a table without a head: {}", rows[0]));
            return String::new();
        }
        let kinds: Vec<_> = divider
            .iter()
            .map(|cell| match cell.starts_with(':') {
                false if cell.ends_with(':') => " class=\"number\"",
                _ => "",
            })
            .collect();
        let mut line = |row: &str, cell_of: &dyn Fn(usize, String) -> String| -> String {
            let found = cells(row);
            if found.len() != head.len() {
                self.wrong.push(format!("a row with other columns: {row}"));
                return String::new();
            }
            let cells: String = found
                .iter()
                .enumerate()
                .map(|(index, cell)| {
                    let html = self.inline(cell);
                    self.word_end();
                    cell_of(index, html)
                })
                .collect();
            format!("<tr>{cells}</tr>")
        };
        let titles = line(rows[0], &|index, html| match html.is_empty() {
            true => "<td></td>".to_string(),
            false => format!("<th scope=\"col\"{}>{html}</th>", kinds[index]),
        });
        let body: String = rows[2..]
            .iter()
            .map(|row| {
                line(row, &|index, html| match index {
                    0 => format!("<th scope=\"row\">{html}</th>"),
                    _ => format!("<td{}>{html}</td>", kinds[index]),
                })
            })
            .collect();
        let name = head.join(", ").replace(['`', '*'], "");
        format!(
            "<div class=\"table-scroll guide-table\" tabindex=\"0\" role=\"region\" aria-label=\"{}\"><table><thead>{titles}</thead><tbody>{body}</tbody></table></div>\n",
            escape(&name)
        )
    }

    fn inline(&mut self, text: &str) -> String {
        let mut html = String::new();
        let mut rest = text;
        while let Some(letter) = rest.chars().next() {
            if let Some(after) = rest.strip_prefix('\\') {
                match after.chars().next() {
                    Some(next) if PUNCTUATION.contains(next) => {
                        self.plain(&next.to_string(), &mut html);
                        rest = &after[next.len_utf8()..];
                    }
                    _ => {
                        self.plain("\\", &mut html);
                        rest = after;
                    }
                }
                continue;
            }
            if letter == '`' {
                let ticks = rest.bytes().take_while(|byte| *byte == b'`').count();
                let (mark, after) = rest.split_at(ticks);
                if let Some((code, after)) = after.split_once(mark) {
                    let code = match code.strip_prefix(' ').and_then(|it| it.strip_suffix(' ')) {
                        Some(inner) if inner.contains('`') => inner,
                        _ => code,
                    };
                    html.push_str("<code>");
                    self.plain(code, &mut html);
                    html.push_str("</code>");
                    rest = after;
                } else {
                    self.wrong.push(format!("` without its end: {text}"));
                    return html;
                }
                continue;
            }
            if let Some(after) = rest.strip_prefix("**") {
                if let Some((strong, after)) = after.split_once("**") {
                    let strong = self.inline(strong);
                    html.push_str(&format!("<strong>{strong}</strong>"));
                    rest = after;
                    continue;
                }
                self.wrong.push(format!("** without its end: {text}"));
                return html;
            }
            if letter == '*' && rest[1..].starts_with(|next: char| !next.is_whitespace()) {
                if let Some((weak, after)) = rest[1..].split_once('*') {
                    let weak = self.inline(weak);
                    html.push_str(&format!("<em>{weak}</em>"));
                    rest = after;
                    continue;
                }
            }
            if letter == '[' {
                if let Some((words, target, after)) = parts_of_a_link(rest) {
                    let address = (self.link)(target).unwrap_or_else(|error| {
                        self.wrong.push(error);
                        String::new()
                    });
                    let words = self.inline(words);
                    html.push_str(&anchor(&address, &words));
                    rest = after;
                    continue;
                }
            }
            if letter == '<' {
                let found = rest[1..].split_once('>');
                match found.filter(|(inner, _)| inner.starts_with("https://")) {
                    Some((address, after)) => {
                        html.push_str(&format!("<a href=\"{0}\">", escape(address)));
                        self.plain(address, &mut html);
                        html.push_str("</a>");
                        rest = after;
                        continue;
                    }
                    None if rest[1..]
                        .starts_with(|c: char| c.is_ascii_alphabetic() || c == '/') =>
                    {
                        self.wrong.push(format!("HTML in a text: {text}"));
                        return html;
                    }
                    None => {}
                }
            }
            if rest.starts_with("![") {
                self.wrong.push(format!("a picture: {text}"));
                return html;
            }
            let end = rest[letter.len_utf8()..]
                .find(['\\', '`', '*', '[', '<', '!'])
                .map_or(rest.len(), |end| end + letter.len_utf8());
            self.plain(&rest[..end], &mut html);
            rest = &rest[end..];
        }
        html
    }

    fn plain(&mut self, words: &str, html: &mut String) {
        self.add(words);
        html.push_str(&escape(words));
    }
}

fn run(lines: &[&str], belongs: impl Fn(&str) -> bool) -> usize {
    lines
        .iter()
        .position(|line| !belongs(line))
        .unwrap_or(lines.len())
}

fn anchor(address: &str, words: &str) -> String {
    format!("<a href=\"{}\">{words}</a>", escape(address))
}

/// `[words](target)`, where words may hold brackets in pairs.
fn parts_of_a_link(text: &str) -> Option<(&str, &str, &str)> {
    let mut depth = 0;
    let end = text.char_indices().find_map(|(at, letter)| {
        match letter {
            '[' => depth += 1,
            ']' => depth -= 1,
            _ => {}
        }
        (depth == 0).then_some(at)
    })?;
    let (target, after) = text[end + 1..].strip_prefix('(')?.split_once(')')?;
    Some((&text[1..end], target, after))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(source: &str) -> Result<Page, Vec<String>> {
        page("x", "", source, &|target| match target {
            "nowhere.md" => Err("nowhere.md does not exist".to_string()),
            target => Ok(format!("guide:{target}")),
        })
    }

    #[test]
    fn everything_the_documents_use_is_read() {
        let page = read(
            "# A `b` & c\n\nOne\ntwo **three** *four* 2 * 3 \\* <https://a.test/>.\n\n\
             ## A [link](to.md#x), a list\n\n- one\n- two\n  more\n\n  ```bash\n  a <b>\n\n  c\n  ```\n- three\n  1. in\n  2. it\n\n\
             3. from three\n\n## A link, a list\n\n> a note\n> - with a list\n\n\
             | A | B |\n| --- | ---: |\n| `x|y`\\|z | 1 |\n\n<!-- nothing -->\n### Third\nEnd\n",
        );
        // A bar in code needs a backslash in a table, as on GitHub.
        assert!(page.unwrap_err()[0].contains("a row with other columns"));
        let page = read(
            "# A `b` & c\n\nOne\ntwo **three** *four* 2 * 3 \\* <https://a.test/>.\n\n\
             ## A [link](to.md#x), a list\n\n- one\n- two\n  more\n\n  ```bash\n  a <b>\n\n  c\n  ```\n- three\n  1. in\n  2. it\n\n\
             3. from three\n\n## A link, a list\n\n> a note\n> - with a list\n\n\
             | A | B |\n| --- | ---: |\n| `x\\|y` | 1 |\n\n<!-- nothing -->\n### Third\nEnd\n",
        )
        .unwrap();
        assert_eq!(page.title, "A b & c");
        let expected = "<p>One\ntwo <strong>three</strong> <em>four</em> 2 * 3 * <a href=\"https://a.test/\">https://a.test/</a>.</p>\n\
            <h2 id=\"a-link-a-list\">A <a href=\"guide:to.md#x\">link</a>, a list</h2>\n\
            <ul>\n<li>one</li>\n<li>two\nmore\n<div class=\"guide-code\"><pre tabindex=\"0\"><code class=\"language-bash\">a &lt;b&gt;\n\nc</code></pre></div></li>\n\
            <li>three\n<ol>\n<li>in</li>\n<li>it</li>\n</ol></li>\n</ul>\n<ol start=\"3\">\n<li>from three</li>\n</ol>\n\
            <h2 id=\"a-link-a-list-1\">A link, a list</h2>\n\
            <div class=\"callout\" role=\"note\">\n<p>a note</p>\n<ul>\n<li>with a list</li>\n</ul>\n</div>\n\
            <div class=\"table-scroll guide-table\" tabindex=\"0\" role=\"region\" aria-label=\"A, B\"><table><thead><tr><th scope=\"col\">A</th><th scope=\"col\" class=\"number\">B</th></tr></thead><tbody><tr><th scope=\"row\"><code>x|y</code></th><td class=\"number\">1</td></tr></tbody></table></div>\n\
            <h3 id=\"third\">Third</h3>\n<p>End</p>\n";
        assert_eq!(page.html, expected);
        let ids: Vec<_> = page.sections.iter().map(|it| it.id.as_str()).collect();
        assert_eq!(ids, ["a-link-a-list", "a-link-a-list-1", "third"]);
        assert!(page.entries[1].text.contains("a <b>"));
        assert_eq!(page.entries[3].heading, "Third");
    }

    #[test]
    fn what_it_does_not_know_is_a_mistake() {
        for (source, wrong) in [
            ("words", "a title is missing"),
            ("# A\n# B", "a second title"),
            ("# A\n<b>x</b>", "HTML in a text"),
            ("# A\n![x](y.png)", "a picture"),
            ("# A\n```\nx", "code without its end"),
            ("# A\n| a |\n| b |", "a table without a head"),
            ("# A\n[x](nowhere.md)", "nowhere.md does not exist"),
            ("# A\n**x", "** without its end"),
        ] {
            let found = read(source).unwrap_err().join("\n");
            assert!(found.contains(wrong), "{source:?}: {found}");
        }
        // Nothing written in a document becomes HTML.
        let page = read("# A <\n`<script>` 1 < 2 & \"x\"").unwrap();
        assert!(page.html.contains("&lt;script&gt;") && page.html.contains("1 &lt; 2 &amp;"));
    }
}
