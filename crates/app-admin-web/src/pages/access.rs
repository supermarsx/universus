//! Who may do what, and how long things are kept.

use platform_auth::Permission;

use super::{AdminPage, Group};

pub(crate) const PAGES: &[AdminPage] = &[
    AdminPage {
        path: "/staff",
        title: "configuration.staff.title",
        group: Group::System,
        icon: "alliance",
        needs: &[Permission::AdminManage],
        in_tab_bar: false,
        body: r#"<div data-view="staff" aria-busy="true"></div>"#,
    },
    AdminPage {
        path: "/retention",
        title: "configuration.retention.title",
        group: Group::System,
        icon: "admin-retention",
        needs: &[Permission::PrivacyRead, Permission::PaymentsRead],
        in_tab_bar: false,
        body: r#"<div data-view="retention" aria-busy="true"></div>"#,
    },
];
