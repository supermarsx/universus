//! Services, bots and message delivery.

use super::{waiting_for_api, AdminRoute};

pub(crate) const ROUTES: &[AdminRoute] = &[
    AdminRoute {
        suffix: "/monitoring",
        title: "Admin Monitoring",
        nav_order: 40,
        body: monitoring,
    },
    AdminRoute {
        suffix: "/sms-service",
        title: "Admin SMS Service",
        nav_order: 90,
        body: |base_path| waiting_for_api("Admin SMS Service", base_path),
    },
    AdminRoute {
        suffix: "/bots",
        title: "Admin Bot Management",
        nav_order: 100,
        body: |base_path| waiting_for_api("Admin Bot Management", base_path),
    },
    AdminRoute {
        suffix: "/bots.html",
        title: "Admin Bot Management",
        nav_order: 100,
        body: |base_path| waiting_for_api("Admin Bot Management", base_path),
    },
];

fn monitoring(_base_path: &str) -> String {
    r#"<section id="system-health" class="panel"><h2>Service monitoring</h2><div id="service-status" class="empty-state">Monitoring is owned by the admin API and observability service; this route is access-controlled but not yet data-connected.</div></section>"#.to_string()
}
