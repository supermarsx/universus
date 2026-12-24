//! Pages, one module per area.
//!
//! An area lists its pages in `ROUTES` and supplies their contents through
//! `body_for`. Contents are templates: `{{area.key}}` is replaced by the text
//! of that key in the player's language. `title` names a page in the code; the
//! shown title is the text `page.<path>` in the locale file of the area.
//! The admin pages are in the `app-admin-web` crate.

use std::sync::LazyLock;

pub(crate) mod account;
pub(crate) mod ads;
pub(crate) mod assistant;
pub(crate) mod commerce;
pub(crate) mod errors;
#[cfg(debug_assertions)]
pub(crate) mod gallery;
pub(crate) mod gameplay;
pub(crate) mod help;
pub(crate) mod public;
pub(crate) mod social;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AccessLevel {
    Public,
    Authenticated,
}

#[derive(Clone, Copy)]
pub(crate) struct RouteEntry {
    pub(crate) path: &'static str,
    pub(crate) title: &'static str,
    pub(crate) access: AccessLevel,
    pub(crate) nav_section: Option<&'static str>,
    /// Position in the navigation, across all areas.
    pub(crate) nav_order: u16,
}

/// All pages of the player site, in navigation order.
pub(crate) fn routes() -> &'static [RouteEntry] {
    static ROUTES: LazyLock<Vec<RouteEntry>> = LazyLock::new(|| {
        let mut routes = [
            public::ROUTES,
            gameplay::ROUTES,
            social::ROUTES,
            commerce::ROUTES,
            account::ROUTES,
            ads::ROUTES,
            help::ROUTES,
        ]
        .concat();
        routes.sort_by_key(|entry| entry.nav_order);
        routes
    });
    &ROUTES
}

/// Generate contextual body HTML for each page type.
/// A page that the script named by `view` fills.
pub(crate) fn view(view: &str) -> String {
    format!(
        r#"<div data-view="{view}"><div class="loading-state"><span class="spinner" aria-hidden="true"></span>{{{{gameplay.loading}}}}</div></div>"#
    )
}

pub(crate) fn page_body_for(title: &str) -> String {
    public::body_for(title)
        .or_else(|| gameplay::body_for(title))
        .or_else(|| social::body_for(title))
        .or_else(|| commerce::body_for(title))
        .or_else(|| account::body_for(title))
        .or_else(|| ads::body_for(title))
        .unwrap_or_else(|| {
            errors::contract_gap(
                title,
                "{{errors.no_contents}}",
                "/overview",
                "{{errors.to_overview}}",
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_entries_have_valid_paths() {
        for entry in routes() {
            assert!(
                entry.path.starts_with('/'),
                "path must start with /: {}",
                entry.path
            );
            assert!(
                !entry.title.is_empty(),
                "title must not be empty for {}",
                entry.path
            );
        }
    }

    #[test]
    fn no_duplicate_route_paths() {
        let mut seen = std::collections::HashSet::new();
        for entry in routes() {
            assert!(
                seen.insert(entry.path),
                "duplicate route path: {}",
                entry.path
            );
        }
    }
}
