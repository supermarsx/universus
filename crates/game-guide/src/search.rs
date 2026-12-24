//! What the search in the browser finds of a chapter. The search itself is in
//! `assets/search.js`.

use crate::markup::{plain, Block, Text};
use crate::site::Entry;

/// Each section, after what stands before the first one. The summary is not
/// in it: the index puts that in front itself. `more` are words for the chapter
/// that it does not say.
pub(crate) fn entries(text: &Text, more: &str) -> Vec<Entry> {
    let mut entries = vec![Entry {
        heading: text.title.clone(),
        more: more.to_string(),
        ..Entry::default()
    }];
    for block in &text.blocks {
        let words = &mut entries.last_mut().expect("the first entry").text;
        let mut add = |more: &str| {
            if !words.is_empty() {
                words.push(' ');
            }
            words.push_str(more);
        };
        match block {
            Block::Heading { id, text } => entries.push(Entry {
                section: Some(id.clone()),
                heading: text.clone(),
                ..Entry::default()
            }),
            Block::Paragraph(line) | Block::Remark(line) => add(&plain(line)),
            Block::List { entries, .. } => entries.iter().for_each(|entry| add(&plain(entry))),
            Block::Table(table) => {
                add(&table.caption);
                // The names, not the numbers.
                for row in &table.rows {
                    add(&row[0]);
                }
            }
        }
    }
    entries
}
