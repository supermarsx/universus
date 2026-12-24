//! Pages ask for icons by name. No page may ask for one that does not exist,
//! and none may be there that nobody shows.

use std::collections::BTreeSet;
use std::path::Path;

const SVG: &str = include_str!("../static/icons.svg");
const DRAWN: &str = include_str!("../static/icons/icons.css");

/// Names that pages put together from a prefix and a key of the rules.
const PREFIXES: [&str; 6] = ["u-", "b-", "t-", "o-", "l-", "m-"];

fn sources(folder: &Path, all: &mut String) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, all);
        } else if path
            .extension()
            .is_some_and(|end| end == "rs" || end == "js")
        {
            all.push_str(&std::fs::read_to_string(path).unwrap());
        }
    }
}

/// The scripts and pages of the game and of the admin site.
fn both_sites() -> String {
    let own = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut all = String::new();
    sources(&own.join("src"), &mut all);
    sources(&own.join("../app-admin-web/src"), &mut all);
    all
}

fn names<'a>(text: &'a str, before: &str, after: char) -> BTreeSet<&'a str> {
    text.split(before)
        .skip(1)
        .filter_map(|rest| rest.split(after).next())
        .collect()
}

#[test]
fn every_icon_a_page_asks_for_exists() {
    let sources = both_sites();
    let there = names(SVG, "<symbol id=\"", '"');
    let asked: BTreeSet<_> = names(&sources, "icon('", '\'')
        .into_iter()
        .chain(names(&sources, "icon(\"", '"'))
        .filter(|name| !name.is_empty() && !name.ends_with('-'))
        .collect();
    assert!(asked.len() > 30, "the search no longer finds the calls");
    let missing: Vec<_> = asked.difference(&there).collect();
    assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn every_icon_is_shown_somewhere() {
    let sources = both_sites();
    let quoted = |name: &str| {
        ['\'', '"', '`']
            .iter()
            .any(|quote| sources.contains(&format!("{quote}{name}{quote}")))
    };
    let unused: Vec<_> = names(SVG, "<symbol id=\"", '"')
        .into_iter()
        .filter(|name| !PREFIXES.iter().any(|prefix| name.starts_with(prefix)))
        .filter(|name| !quoted(name))
        .collect();
    assert!(unused.is_empty(), "{unused:?}");
    for prefix in PREFIXES {
        let used = ['\'', '"', '`']
            .iter()
            .any(|quote| sources.contains(&format!("{quote}{prefix}")));
        assert!(used, "nobody shows an icon {prefix}*");
    }
}

/// The line icon stays below a drawn one, for forced colours and for the time
/// until the picture is there.
#[test]
fn every_drawn_icon_has_its_line_icon() {
    let there = names(SVG, "<symbol id=\"", '"');
    let drawn: BTreeSet<_> = DRAWN
        .lines()
        .filter(|line| line.contains("background-position"))
        .filter_map(|line| line.trim().strip_prefix(".i-")?.split(' ').next())
        .collect();
    assert!(drawn.len() > 100, "the rules of the icons look different");
    let missing: Vec<_> = drawn.difference(&there).collect();
    assert!(missing.is_empty(), "{missing:?}");
}

/// `background` in the rule for a whole sheet would undo the place of every
/// icon in it, and all of them would show the first one.
#[test]
fn the_rule_of_a_sheet_leaves_the_places_alone() {
    let sheets: Vec<_> = DRAWN
        .lines()
        .filter(|line| line.contains("image-set("))
        .collect();
    assert_eq!(sheets.len(), 2, "the rules of the icons look different");
    for rule in sheets {
        assert!(!rule.contains("background:"), "{rule}");
        assert!(!rule.contains("background-position"), "{rule}");
    }
}
