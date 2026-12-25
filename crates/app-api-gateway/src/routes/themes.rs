//! How the site looks for the player who is signed in (UIX-010 to UIX-012).
//!
//! Every route is about the caller. There is no way to name another player, so
//! nobody's CSS ever reaches anybody else.

use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, put};
use axum::{Extension, Router};
use platform_auth::Claims;
use platform_db::{LookChange, PlayerLook, PremiumShopError, FREE_THEMES};
use serde::Deserialize;
use serde_json::{json, Value};

use super::messages::{body, caller, Body, Db, Handled};
use super::staff_view::is_view;
use crate::auth_guard::{refusal, AuthUser};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::custom_css::{self, CleanCss};
use crate::response::{not_found, service_unavailable, success, Rejection};

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/themes", ActorPolicy::Public),
    rule!("GET", "/api/themes/:id", ActorPolicy::Public),
    rule!("GET", "/api/themes/current", ActorPolicy::Player),
    rule!("GET", "/api/themes/user/custom-css", ActorPolicy::Player),
    rule!("PUT", "/api/themes/user/custom-css", ActorPolicy::Player),
    rule!("GET", "/api/themes/user/preferences", ActorPolicy::Player),
    rule!("PUT", "/api/themes/user/preferences", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/themes/current", get(current_theme_handler))
        .route("/api/themes", get(list_themes_handler))
        .route("/api/themes/:id", get(theme_by_key_handler))
        .route("/api/themes/user/preferences", get(get_preferences_handler))
        .route(
            "/api/themes/user/preferences",
            put(update_preferences_handler)
                .route_layer(axum::middleware::from_fn(super::shop::purchase_session)),
        )
        .route("/api/themes/user/custom-css", get(get_custom_css_handler))
        .route(
            "/api/themes/user/custom-css",
            put(update_custom_css_handler),
        )
}

fn failed(error: PremiumShopError) -> Rejection {
    match error {
        PremiumShopError::Conflict(platform_db::PURCHASE_2FA_REQUIRED) => {
            return super::shop::purchase_factor_required()
        }
        PremiumShopError::NotFound("theme") => refusal(
            StatusCode::NOT_FOUND,
            "theme_not_owned",
            "You do not have this theme",
        ),
        PremiumShopError::NotFound(_) => not_found("Player not found"),
        PremiumShopError::Invalid("look") => refusal(
            StatusCode::BAD_REQUEST,
            "unknown_choice",
            "There is no such choice",
        ),
        PremiumShopError::Invalid(_) => refusal(
            StatusCode::BAD_REQUEST,
            "custom_css_too_large",
            "The CSS may have 32 KB at most",
        ),
        error => {
            tracing::error!(%error, "themes database error");
            service_unavailable("Themes are unavailable")
        }
    }
    .into()
}

fn free_theme(key: &str) -> Value {
    json!({"key": key, "style": key, "owned": false})
}

/// Themes that everybody has. The site has their names and colours.
async fn list_themes_handler() -> Response {
    success(FREE_THEMES.map(free_theme))
}

async fn theme_by_key_handler(Path(key): Path<String>) -> Response {
    match FREE_THEMES.iter().find(|theme| **theme == key) {
        Some(theme) => success(free_theme(theme)),
        None => not_found("There is no such theme"),
    }
}

/// What the site needs to draw a page. The CSS has passed the filter now, not
/// only when it was saved.
async fn current_theme_handler(
    AuthUser(user): AuthUser,
    Extension(claims): Extension<Claims>,
    Extension(db): Db,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let look = database.player_look(user_id).await.map_err(failed)?;
    // Staff who look at the game see the theme, but a player's own CSS reaches
    // nobody else: it could hide the banner of the view.
    let css = if look.custom_css_enabled && !is_view(&claims) {
        custom_css::clean(&look.custom_css).css
    } else {
        String::new()
    };
    Ok(success(json!({
        "style": look.style,
        "highContrast": look.high_contrast,
        "motion": look.motion,
        "motionAsked": look.motion_asked,
        // For a site of the version before, while a new one is rolled out.
        "reduceMotion": look.motion == "reduced",
        "pageHeader": look.page_header,
        "backdrop": look.backdrop,
        "customCss": css,
    })))
}

async fn preferences(database: &platform_db::Database, user_id: i32, look: PlayerLook) -> Handled {
    let owned = database.owned_themes(user_id).await.map_err(failed)?;
    let mut themes = FREE_THEMES.map(free_theme).to_vec();
    themes.extend(owned.iter().map(|theme| {
        json!({
            "key": theme.code,
            "style": theme.style,
            "name": theme.name,
            "description": theme.description,
            "owned": true,
        })
    }));
    Ok(success(json!({
        "themeKey": look.theme,
        "motion": look.motion,
        "motionAsked": look.motion_asked,
        // For a page of the version before that is still open.
        "reduceMotion": look.motion == "reduced",
        "highContrast": look.high_contrast,
        "pageHeader": look.page_header,
        "backdrop": look.backdrop,
        "themes": themes,
    })))
}

async fn get_preferences_handler(AuthUser(user): AuthUser, Extension(db): Db) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let look = database.player_look(user_id).await.map_err(failed)?;
    preferences(&database, user_id, look).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateThemePreferencesRequest {
    theme_key: Option<String>,
    motion: Option<String>,
    /// From a page of the version before that is still open.
    reduce_motion: Option<bool>,
    high_contrast: Option<bool>,
    page_header: Option<String>,
    backdrop: Option<String>,
}

async fn update_preferences_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<UpdateThemePreferencesRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?;
    let look = database
        .change_look(
            user_id,
            &LookChange {
                theme: input.theme_key,
                motion: input.motion.or_else(|| {
                    let reduced = input.reduce_motion?;
                    Some(if reduced { "reduced" } else { "auto" }.to_string())
                }),
                high_contrast: input.high_contrast,
                page_header: input.page_header,
                backdrop: input.backdrop,
            },
        )
        .await
        .map_err(failed)?;
    preferences(&database, user_id, look).await
}

/// `applied` is what a browser gets, `removed` what the filter left out.
fn custom_css(look: &PlayerLook) -> Response {
    let CleanCss { css, removed } = custom_css::clean(&look.custom_css);
    success(json!({
        "customCss": look.custom_css,
        "enabled": look.custom_css_enabled,
        "applied": css,
        "removed": removed,
        "maxBytes": custom_css::MAX_BYTES,
    }))
}

async fn get_custom_css_handler(AuthUser(user): AuthUser, Extension(db): Db) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let look = database.player_look(user_id).await.map_err(failed)?;
    Ok(custom_css(&look))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateCustomCssRequest {
    css: String,
    enabled: bool,
}

async fn update_custom_css_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<UpdateCustomCssRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?;
    let look = database
        .save_custom_css(user_id, &input.css, input.enabled)
        .await
        .map_err(failed)?;
    Ok(custom_css(&look))
}
