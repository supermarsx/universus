//! Players.

use super::AdminRoute;

pub(crate) const ROUTES: &[AdminRoute] = &[AdminRoute {
    suffix: "/users",
    title: "Admin Users",
    nav_order: 30,
    body: users,
}];

fn users(_base_path: &str) -> String {
    r#"<section id="user-search" class="panel"><h2>User operations</h2><p>User search and mutations require the separate admin API; no synthetic user records are shown.</p><table><thead><tr><th>ID</th><th>Username</th><th>Role</th><th>Status</th><th>Actions</th></tr></thead><tbody id="user-table"><tr><td colspan="5" class="empty-state compact">Admin API bridge not connected.</td></tr></tbody></table></section>"#.to_string()
}
