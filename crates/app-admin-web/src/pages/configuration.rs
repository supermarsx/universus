//! Game settings and events.

use super::{waiting_for_api, AdminRoute};

pub(crate) const ROUTES: &[AdminRoute] = &[
    AdminRoute {
        suffix: "/settings",
        title: "Admin Settings",
        nav_order: 50,
        body: |base_path| waiting_for_api("Admin Settings", base_path),
    },
    AdminRoute {
        suffix: "/events",
        title: "Admin Events",
        nav_order: 60,
        body: |base_path| waiting_for_api("Admin Events", base_path),
    },
];
