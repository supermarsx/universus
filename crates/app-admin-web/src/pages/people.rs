//! Players, and what of theirs got stuck.

use platform_auth::Permission;

use super::{AdminPage, Group};

pub(crate) const PAGES: &[AdminPage] = &[
    // `?id=` opens one player.
    AdminPage {
        path: "/players",
        title: "people.title",
        group: Group::People,
        icon: "account",
        needs: &[Permission::UserRead],
        in_tab_bar: true,
        body: r#"<div data-running-view class="callout running-view" hidden></div>
<div data-view="players" class="sheet-of-parts" aria-busy="true"></div>"#,
    },
    AdminPage {
        path: "/repairs",
        title: "people.repairs",
        group: Group::People,
        icon: "fleet",
        needs: &[Permission::FleetManage, Permission::GameResources],
        in_tab_bar: false,
        body: r#"<div data-view="repairs" class="sheet-of-parts" aria-busy="true">
<section class="panel" data-fleets><h2>{{people.stuck}}</h2><p class="field-hint">{{people.stuck.text}}</p><div data-list></div></section>
<section class="panel" data-orders><h2>{{people.failed}}</h2><p class="field-hint">{{people.failed.text}}</p><div data-list></div></section>
</div>"#,
    },
];
