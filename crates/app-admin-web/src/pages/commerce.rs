//! Payments, the shop and ads.

use platform_auth::Permission;

use super::{AdminPage, Group};

pub(crate) const PAGES: &[AdminPage] = &[
    AdminPage {
        path: "/support",
        title: "configuration.support.title",
        group: Group::Business,
        icon: "admin-support",
        needs: &[Permission::PrivacyManage],
        in_tab_bar: false,
        body: r#"<div data-view="support" aria-busy="true"></div>"#,
    },
    AdminPage {
        path: "/payments",
        title: "configuration.payments.title",
        group: Group::Business,
        icon: "darkMatter",
        needs: &[Permission::PaymentsRead, Permission::PaymentsReconcile],
        in_tab_bar: false,
        body: r#"<div data-view="payments" aria-busy="true"></div>"#,
    },
    AdminPage {
        path: "/shop",
        title: "configuration.shop.title",
        group: Group::Business,
        icon: "shop",
        needs: &[Permission::ShopAnalytics, Permission::PaymentsRead],
        in_tab_bar: false,
        body: r#"<div data-view="shop" aria-busy="true"></div>"#,
    },
    AdminPage {
        path: "/ads",
        title: "configuration.ads.title",
        group: Group::Business,
        icon: "flag",
        needs: &[Permission::AdsManage, Permission::AdsConsent],
        in_tab_bar: false,
        body: r#"<div data-view="ads" aria-busy="true"></div>"#,
    },
];
