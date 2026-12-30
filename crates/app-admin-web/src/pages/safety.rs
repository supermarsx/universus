//! Reports, anti-cheat, appeals, the chat log and approvals.

use platform_auth::Permission;

use super::{AdminPage, Group};

pub(crate) const PAGES: &[AdminPage] = &[
    // `?case=` opens one case, here and for anti-cheat.
    AdminPage {
        path: "/reports",
        title: "safety.reports.title",
        group: Group::Safety,
        icon: "reports",
        needs: &[Permission::ReportsRead],
        in_tab_bar: true,
        body: r#"<div data-view="reports" class="sheet-of-parts" aria-busy="true"></div>"#,
    },
    AdminPage {
        path: "/anticheat",
        title: "safety.anticheat.title",
        group: Group::Safety,
        icon: "phalanx",
        needs: &[Permission::ReportsRead],
        in_tab_bar: true,
        body: r#"<div data-view="anticheat" class="sheet-of-parts" aria-busy="true"></div>"#,
    },
    AdminPage {
        path: "/appeals",
        title: "safety.appeals.title",
        group: Group::Safety,
        icon: "admin-appeals",
        needs: &[Permission::ReportsRead],
        in_tab_bar: false,
        body: r#"<div data-view="appeals" class="sheet-of-parts" aria-busy="true"></div>"#,
    },
    AdminPage {
        path: "/chat-log",
        title: "safety.chat.title",
        group: Group::Safety,
        icon: "admin-chat-log",
        needs: &[Permission::ContentModerate],
        in_tab_bar: false,
        body: r#"<div data-view="chat-log" class="sheet-of-parts" aria-busy="true"></div>"#,
    },
    // What an assistant asked for and a second person has to allow.
    AdminPage {
        path: "/approvals",
        title: "approvals.title",
        group: Group::Safety,
        icon: "check",
        needs: &[Permission::McpApprove],
        in_tab_bar: false,
        body: r#"<div data-view="approvals" class="sheet-of-parts" aria-busy="true"></div>"#,
    },
];
