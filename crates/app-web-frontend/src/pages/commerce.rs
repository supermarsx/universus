//! Shop pages.

use super::{AccessLevel, RouteEntry};

pub(crate) const ROUTES: &[RouteEntry] = &[
    RouteEntry {
        path: "/shop",
        title: "Shop",
        access: AccessLevel::Authenticated,
        nav_section: Some("shop"),
        nav_order: 90,
    },
    RouteEntry {
        path: "/shop.html",
        title: "Shop",
        access: AccessLevel::Authenticated,
        nav_section: Some("shop"),
        nav_order: 90,
    },
    RouteEntry {
        path: "/matrix-shop",
        title: "Matrix Shop",
        access: AccessLevel::Authenticated,
        nav_section: Some("shop"),
        nav_order: 110,
    },
    RouteEntry {
        path: "/matrix-shop.html",
        title: "Matrix Shop",
        access: AccessLevel::Authenticated,
        nav_section: Some("shop"),
        nav_order: 110,
    },
];

pub(crate) fn body_for(title: &str) -> Option<String> {
    let body = match title {
        "Shop" => r#"<div id="shop-items" data-view="shop"><div id="dark-matter-balance" class="loading-state"><span class="spinner" aria-hidden="true"></span>Loading verified catalogue…</div></div>"#.to_string(),
        "Matrix Shop" => r#"<div id="shop-items" data-view="matrix-shop"><div id="dark-matter-balance" class="loading-state"><span class="spinner" aria-hidden="true"></span>Decoding Matrix catalogue…</div></div>"#.to_string(),
        _ => return None,
    };
    Some(body)
}

#[cfg(test)]
mod tests {
    use crate::client::CLIENT_JS;
    use crate::pages::page_body_for;

    #[test]
    fn shop_views_are_progressive_and_contract_wired() {
        let body = page_body_for("Shop");
        assert!(body.contains("data-view=\"shop\""));
        assert!(!body.contains("Content for"));
        assert!(CLIENT_JS.contains("/api/shop/purchase-preview"));
    }
}
