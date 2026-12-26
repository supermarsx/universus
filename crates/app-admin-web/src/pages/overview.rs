//! What needs attention, and the state of the game in figures.

use super::{AdminPage, Group};

pub(crate) const PAGES: &[AdminPage] = &[
    AdminPage {
        path: "/",
        title: "overview.title",
        group: Group::Start,
        icon: "overview",
        needs: &[],
        in_tab_bar: true,
        body: r#"<div data-view="overview" aria-busy="true"></div>"#,
    },
    AdminPage {
        path: "/staff-chat",
        title: "admin.chat.title",
        group: Group::Start,
        icon: "chat",
        needs: &[platform_auth::Permission::StaffChat],
        in_tab_bar: false,
        body: r#"<div data-view="staff-chat" aria-busy="true"></div>"#,
    },
];
