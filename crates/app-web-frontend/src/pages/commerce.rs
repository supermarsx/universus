//! Shop pages.

use super::{AccessLevel, RouteEntry};

pub(crate) const ROUTES: &[RouteEntry] = &[
    RouteEntry {
        path: "/funding",
        title: "Funding",
        access: AccessLevel::Authenticated,
        nav_section: Some("shop"),
        nav_order: 120,
    },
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

/// The scripts in `client/commerce` fill these pages.
pub(crate) fn body_for(title: &str) -> Option<String> {
    match title {
        "Funding" => Some(super::view("funding")),
        "Shop" => Some(super::view("shop")),
        "Matrix Shop" => Some(super::view("matrix-shop")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::CLIENT_JS;

    #[test]
    fn every_page_has_a_registered_view() {
        for entry in ROUTES {
            let body = body_for(entry.title).unwrap_or_else(|| panic!("{} is empty", entry.path));
            let view = body.split('"').nth(1).unwrap();
            assert!(
                CLIENT_JS.contains(&format!("registerView('{view}'")),
                "{view} has no loader"
            );
        }
    }

    #[test]
    fn the_scripts_call_the_routes_of_the_gateway() {
        for endpoint in [
            "/api/shop/purchases",
            "/api/shop/quote",
            "/api/shop/custom-purchases",
            "/api/shop/gifts",
            "/api/shop/dark-matter",
            "/api/payments/offer",
            "/api/payments/orders",
            "/api/shop-enhanced/promotions/validate",
        ] {
            assert!(CLIENT_JS.contains(endpoint), "{endpoint} is not used");
        }
    }

    /// The page may never tick a consent, or choose a provider, for the buyer.
    #[test]
    fn the_checkout_chooses_nothing_for_the_buyer() {
        let checkout = include_str!("../client/commerce/checkout.js");
        for word in [" checked", " selected", "checked>", "value: offer"] {
            assert!(!checkout.contains(word), "{word}");
        }
    }
}
