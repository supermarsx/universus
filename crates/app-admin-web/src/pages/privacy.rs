//! Privacy requests.

use platform_auth::Permission;

use super::{AdminPage, Group};

// `?request=` opens one request.
pub(crate) const PAGES: &[AdminPage] = &[AdminPage {
    path: "/privacy",
    title: "privacy.title",
    group: Group::Safety,
    icon: "privacy",
    needs: &[Permission::PrivacyRead],
    in_tab_bar: true,
    body: r#"<div data-view="privacy" class="sheet-of-parts" aria-busy="true"></div>"#,
}];
