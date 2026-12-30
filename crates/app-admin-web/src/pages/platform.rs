//! The state of the services, statistics, messages, assistants and the rules
//! against cheating.

use platform_auth::Permission;

use super::{AdminPage, Group};

pub(crate) const PAGES: &[AdminPage] = &[
    AdminPage {
        path: "/monitoring",
        title: "watch.monitoring.title",
        group: Group::System,
        icon: "admin-monitoring",
        needs: &[Permission::MonitoringRead],
        in_tab_bar: false,
        body: r#"<div data-view="monitoring" aria-busy="true"></div>"#,
    },
    AdminPage {
        path: "/incidents",
        title: "watch.incidents.title",
        group: Group::System,
        icon: "warning",
        needs: &[Permission::MonitoringRead],
        in_tab_bar: false,
        body: r#"<div data-view="incidents" aria-busy="true"></div>"#,
    },
    AdminPage {
        path: "/statistics",
        title: "watch.statistics.title",
        group: Group::System,
        icon: "admin-statistics",
        needs: &[Permission::AnalyticsView],
        in_tab_bar: false,
        body: r#"<div data-view="statistics" aria-busy="true"></div>"#,
    },
    AdminPage {
        path: "/delivery",
        title: "configuration.delivery.title",
        group: Group::System,
        icon: "messages",
        needs: &[
            Permission::ConfigRead,
            Permission::SmsRead,
            Permission::SecurityManage,
        ],
        in_tab_bar: false,
        body: r#"<div data-view="delivery" aria-busy="true"></div>"#,
    },
    AdminPage {
        path: "/assistants",
        title: "configuration.mcp.title",
        group: Group::System,
        icon: "admin-assistants",
        needs: &[
            Permission::SecurityManage,
            Permission::McpUse,
            Permission::AuditRead,
        ],
        in_tab_bar: false,
        body: r#"<div data-view="assistants" aria-busy="true"></div>"#,
    },
    AdminPage {
        path: "/anticheat-rules",
        title: "configuration.anticheat.title",
        group: Group::System,
        icon: "admin-anticheat-rules",
        needs: &[Permission::ReportsRead],
        in_tab_bar: false,
        body: r#"<div data-view="anticheat-rules" aria-busy="true"></div>"#,
    },
];
