//! Script parts of the shop pages.

pub(super) const VIEWS: &str = concat!(
    include_str!("shared.js"),
    include_str!("shop.js"),
    include_str!("checkout.js"),
    include_str!("funding.js"),
    include_str!("matrix-shop.js"),
);
