//! Dashboard, analytics and audit log.

use super::{waiting_for_api, AdminRoute};

pub(crate) const ROUTES: &[AdminRoute] = &[
    AdminRoute {
        suffix: "",
        title: "Admin",
        nav_order: 10,
        body: |base_path| waiting_for_api("Admin", base_path),
    },
    AdminRoute {
        suffix: ".html",
        title: "Admin",
        nav_order: 10,
        body: |base_path| waiting_for_api("Admin", base_path),
    },
    AdminRoute {
        suffix: "/dashboard",
        title: "Admin Dashboard",
        nav_order: 20,
        body: dashboard,
    },
    AdminRoute {
        suffix: "/analytics",
        title: "Admin Analytics",
        nav_order: 70,
        body: |base_path| waiting_for_api("Admin Analytics", base_path),
    },
    AdminRoute {
        suffix: "/audit",
        title: "Admin Audit Logs",
        nav_order: 80,
        body: |base_path| waiting_for_api("Admin Audit Logs", base_path),
    },
];

fn dashboard(_base_path: &str) -> String {
    r#"<section id="admin-stats" class="panel"><span class="eyebrow">Operations</span><h2>Administration gateway required</h2><p>Admin data lives in the separate admin API. This frontend intentionally does not display invented metrics while that authenticated bridge is still absent.</p><table><thead><tr><th>Surface</th><th>Status</th></tr></thead><tbody id="admin-metrics"><tr><td>Web route access control</td><td><span class="status-chip ally">Active</span></td></tr><tr><td>Admin data bridge</td><td><span class="status-chip war">Not connected</span></td></tr></tbody></table></section>"#.to_string()
}
