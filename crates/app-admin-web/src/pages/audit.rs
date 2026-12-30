//! The audit log, and messages that could not be delivered.

use platform_auth::Permission;

use super::{AdminPage, Group};

pub(crate) const PAGES: &[AdminPage] = &[
    AdminPage {
        path: "/audit",
        title: "audit.title",
        group: Group::Safety,
        icon: "admin-audit",
        needs: &[Permission::AuditRead],
        in_tab_bar: true,
        body: r#"<div data-view="audit" class="sheet-of-parts" aria-busy="true"></div>"#,
    },
    AdminPage {
        path: "/deliveries",
        title: "deliveries.title",
        group: Group::System,
        icon: "admin-deliveries",
        needs: &[Permission::MonitoringRead],
        in_tab_bar: false,
        body: r#"<div data-view="deliveries" class="sheet-of-parts" aria-busy="true"></div>"#,
    },
];
