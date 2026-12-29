//! Settings of the game, universes, bots and shards.

use platform_auth::Permission;

use super::{AdminPage, Group};

const fn page(
    path: &'static str,
    title: &'static str,
    icon: &'static str,
    needs: &'static [Permission],
    body: &'static str,
) -> AdminPage {
    AdminPage {
        path,
        title,
        group: Group::Game,
        icon,
        needs,
        in_tab_bar: false,
        body,
    }
}

pub(crate) const PAGES: &[AdminPage] = &[
    page(
        "/settings",
        "configuration.settings.title",
        "manage",
        &[Permission::GameConfigRead],
        r#"<div data-view="settings" aria-busy="true"></div>"#,
    ),
    page(
        "/universes",
        "configuration.universes.title",
        "galaxy",
        &[Permission::UniverseManage],
        r#"<div data-view="universes" aria-busy="true"></div>"#,
    ),
    page(
        "/player-notices",
        "configuration.notices.title",
        "alerts",
        &[Permission::UniverseManage],
        r#"<div data-view="player-notices" aria-busy="true"></div>"#,
    ),
    page(
        "/registrations",
        "configuration.access.registrations",
        "account",
        &[Permission::UniverseManage],
        r#"<div data-view="registrations" aria-busy="true"></div>"#,
    ),
    page(
        "/achievements",
        "configuration.achievements.title",
        "trophy",
        &[Permission::GameEvents],
        r#"<div data-view="achievements" aria-busy="true"></div>"#,
    ),
    page(
        "/seasons",
        "configuration.seasons.title",
        "trophy",
        &[Permission::GameEvents],
        r#"<div data-view="seasons" aria-busy="true"></div>"#,
    ),
    page(
        "/score-checks",
        "configuration.checks.title",
        "matrix",
        &[Permission::MonitoringRead],
        r#"<div data-view="score-checks" aria-busy="true"></div>"#,
    ),
    page(
        "/bots",
        "configuration.bots.title",
        "account",
        &[Permission::BotManage],
        r#"<div data-view="bots" aria-busy="true"></div>"#,
    ),
    page(
        "/shards",
        "configuration.shards.title",
        "matrix",
        &[Permission::ServerMigrations],
        r#"<div data-view="shards" aria-busy="true"></div>"#,
    ),
];
