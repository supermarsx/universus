//! What needs attention, and the state of the game in figures.

use super::{AdminPage, Group};

pub(crate) const PAGES: &[AdminPage] = &[AdminPage {
    path: "/",
    title: "overview.title",
    group: Group::Start,
    icon: "overview",
    needs: &[],
    in_tab_bar: true,
    body: r#"<div data-view="overview" aria-busy="true"></div>"#,
}];
