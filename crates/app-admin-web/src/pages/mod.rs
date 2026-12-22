//! Admin pages, one module per area, each listing its pages in `ROUTES`.

use std::sync::LazyLock;

mod access;
mod audit;
mod commerce;
mod configuration;
mod people;
mod platform;
mod privacy;
mod safety;

#[derive(Clone, Copy)]
pub(crate) struct AdminRoute {
    /// Appended to the base path.
    pub(crate) suffix: &'static str,
    pub(crate) title: &'static str,
    /// Position in the navigation, across all areas.
    pub(crate) nav_order: u16,
    /// Contents as HTML, given the base path.
    pub(crate) body: fn(&str) -> String,
}

/// All admin pages, in navigation order.
pub(crate) fn routes() -> &'static [AdminRoute] {
    static ROUTES: LazyLock<Vec<AdminRoute>> = LazyLock::new(|| {
        let mut routes = [
            audit::ROUTES,
            people::ROUTES,
            privacy::ROUTES,
            safety::ROUTES,
            platform::ROUTES,
            configuration::ROUTES,
            commerce::ROUTES,
            access::ROUTES,
        ]
        .concat();
        routes.sort_by_key(|route| route.nav_order);
        routes
    });
    &ROUTES
}

/// Contents of a page whose data is not connected yet.
fn waiting_for_api(title: &str, base_path: &str) -> String {
    format!(
        r#"<section class="notice-card contract-gap" role="note"><span class="eyebrow">Contract status</span><h2>{title}</h2><p>This access-controlled route is waiting for a typed bridge to the separate admin API.</p><a class="button secondary" href="{base_path}/dashboard">Return to admin dashboard</a></section>"#
    )
}
