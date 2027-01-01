//! How the site looks for the player who is signed in (UIX-010 to UIX-012).
//!
//! Every route is about the caller. There is no way to name another player, so
//! nobody's CSS ever reaches anybody else.

use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, put};
use axum::{Extension, Router};
use platform_auth::{Claims, LiveSession};
use platform_db::{FloatingChat, LookChange, PlayerLook, PremiumShopError, FREE_THEMES};
use serde::Deserialize;
use serde_json::{json, Value};

use super::messages::{body, caller, Body, Db, Handled};
use super::staff_view::is_view;
use crate::accounts::AccountRepository;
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

/// Settings are managed on the first shard. A problem there may hide the
/// launcher, but must not prevent a player loading their saved theme.
async fn chat_settings(
    accounts: &AccountRepository,
    local: &platform_db::Database,
    claims: &Claims,
    look: &PlayerLook,
) -> FloatingChat {
    let settings = accounts
        .several_shards()
        .map(|router| router.first_shard().database())
        .unwrap_or(local);
    if !is_view(claims) {
        match settings
            .floating_chat(look, local, claims.universe_id)
            .await
        {
            Ok(chat) => return chat,
            Err(error) => tracing::warn!(%error, "floating chat settings unavailable"),
        }
    }
    FloatingChat {
        allowed: false,
        enabled: false,
        position: "right".into(),
        unread: false,
        auto_scroll: false,
        auto_scroll_allowed: false,
    }
}

/// What the site needs to draw a page. The CSS has passed the filter now, not
/// only when it was saved.
async fn current_theme_handler(
    AuthUser(user): AuthUser,
    Extension(accounts): Extension<AccountRepository>,
    Extension(claims): Extension<Claims>,
    Extension(db): Db,
    session: Option<Extension<LiveSession>>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let look = database.player_look(user_id).await.map_err(failed)?;
    let mut chat = chat_settings(&accounts, &database, &claims, &look).await;
    // Restricted players can still load their appearance on privacy pages.
    if session.is_some_and(|s| s.restricted || s.conditions.verification_overdue) {
        chat.allowed = false;
        chat.auto_scroll_allowed = false;
    }
    // Staff who look at the game see the theme, but a player's own CSS reaches
    // nobody else: it could hide the banner of the view.
    let css = if look.custom_css_enabled && !is_view(&claims) {
        custom_css::clean(&look.custom_css).css
    } else {
        String::new()
    };
    let mut response = json!({
        "style": look.style,
        "themeInherited": look.theme_inherited,
        "themeMode": look.theme_mode,
        "keyboardNavigation": look.keyboard_navigation,
        "keyboardNavigationAllowed": look.keyboard_navigation_allowed,
        "sidebarAllowed": look.sidebar_allowed,
        "sidebarMode": look.sidebar_mode,
        "sidebarItems": look.sidebar_items,
        "keyboardKeys": look.keyboard_keys,
        "keyboardDefaults": look.keyboard_defaults,
        "keyboardInherited": look.keyboard_inherited,
        "notificationPopup": look.notification_popup,
        "notificationPopupAllowed": look.notification_popup_allowed,
        "notificationPopupInherited": look.notification_popup_inherited,
        "highContrast": look.high_contrast,
        "motion": look.motion,
        "motionAsked": look.motion_asked,
        // For a site of the version before, while a new one is rolled out.
        "reduceMotion": look.motion == "reduced",
        "pageHeader": look.page_header,
        "backdrop": look.backdrop,
        "chatAllowed": chat.allowed,
        "floatingChat": chat.enabled,
        "chatDock": look.chat_dock,
        "chatDockWidth": look.chat_dock_width,
        "chatDockHeight": look.chat_dock_height,
        "chatPosition": chat.position,
        "chatUnread": chat.unread,
        "showShopNotice": look.show_shop_notice,
        "showSiloNotice": look.show_silo_notice,
        "showForecastNotice": look.show_forecast_notice,
        "confirmQueuePayment": look.confirm_queue_payment,
        "chatAutoScroll": chat.auto_scroll,
        "chatAutoScrollAllowed": chat.auto_scroll_allowed,
        "customCss": css,
    });
    add_order_display(&mut response, &look);
    Ok(success(response))
}

fn add_order_display(response: &mut Value, look: &PlayerLook) {
    response["queueForecasts"] = json!(look.queue_forecasts);
    response["compareForecasts"] = json!(look.compare_forecasts);
    response["orderTimeDisplay"] = json!(look.order_time_display);
    response["orderEndTime"] = json!(look.order_end_time);
    response["orderEndTimeOverride"] = json!(look.order_end_time_override);
}

async fn preferences(
    database: &platform_db::Database,
    user_id: i32,
    look: PlayerLook,
    chat: FloatingChat,
) -> Handled {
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
    let mut response = json!({
        "themeKey": look.theme,
        "chatDock": look.chat_dock,
        "chatDockWidth": look.chat_dock_width,
        "chatDockHeight": look.chat_dock_height,
        "themeMode": look.theme_mode,
        "keyboardNavigation": look.keyboard_navigation,
        "keyboardNavigationAllowed": look.keyboard_navigation_allowed,
        "sidebarAllowed": look.sidebar_allowed,
        "sidebarMode": look.sidebar_mode,
        "sidebarItems": look.sidebar_items,
        "keyboardKeys": look.keyboard_keys,
        "keyboardDefaults": look.keyboard_defaults,
        "keyboardInherited": look.keyboard_inherited,
        "notificationPopup": look.notification_popup,
        "notificationPopupAllowed": look.notification_popup_allowed,
        "notificationPopupInherited": look.notification_popup_inherited,
        "motion": look.motion,
        "motionAsked": look.motion_asked,
        // For a page of the version before that is still open.
        "reduceMotion": look.motion == "reduced",
        "highContrast": look.high_contrast,
        "pageHeader": look.page_header,
        "backdrop": look.backdrop,
        "chatAllowed": chat.allowed,
        "floatingChat": chat.enabled,
        "chatPosition": chat.position,
        "chatUnread": chat.unread,
        "showShopNotice": look.show_shop_notice,
        "showSiloNotice": look.show_silo_notice,
        "showForecastNotice": look.show_forecast_notice,
        "confirmQueuePayment": look.confirm_queue_payment,
        "chatAutoScroll": chat.auto_scroll,
        "chatAutoScrollAllowed": chat.auto_scroll_allowed,
        "dmPrivacy": look.dm_privacy,
        "showStaffBadge": look.show_staff_badge,
        "staffBadgeStyle": look.staff_badge_style,
        "reviewMode": look.review_mode,
        "eligibleStaffRole": look.eligible_staff_role,
        "staffBadgePlaces": look.staff_badge_places,
        "eligibleStaffBadge": look.eligible_staff_badge,
        "themes": themes,
    });
    add_order_display(&mut response, &look);
    Ok(success(response))
}

async fn get_preferences_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Extension(accounts): Extension<AccountRepository>,
    Extension(claims): Extension<Claims>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let look = database.player_look(user_id).await.map_err(failed)?;
    let chat = chat_settings(&accounts, &database, &claims, &look).await;
    preferences(&database, user_id, look, chat).await
}

// A missing field keeps the saved value. JSON null explicitly clears it.
fn popup_choice<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Option<bool>>, D::Error> {
    Option::<bool>::deserialize(input).map(Some)
}

// An explicit null is not a reset. Only an omitted field preserves the value.
fn sidebar_items<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(input).map(Some)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateThemePreferencesRequest {
    theme_key: Option<String>,
    keyboard_navigation: Option<bool>,
    sidebar_mode: Option<String>,
    #[serde(default, deserialize_with = "sidebar_items")]
    sidebar_items: Option<Value>,
    #[serde(default, deserialize_with = "popup_choice")]
    notification_popup: Option<Option<bool>>,
    keyboard_keys: Option<Value>,
    theme_mode: Option<String>,
    motion: Option<String>,
    /// From a page of the version before that is still open.
    reduce_motion: Option<bool>,
    high_contrast: Option<bool>,
    page_header: Option<String>,
    backdrop: Option<String>,
    floating_chat: Option<bool>,
    chat_position: Option<String>,
    chat_dock: Option<[i16; 2]>,
    chat_dock_width: Option<i16>,
    chat_dock_height: Option<i16>,
    chat_unread: Option<bool>,
    chat_auto_scroll: Option<bool>,
    dm_privacy: Option<String>,
    show_staff_badge: Option<bool>,
    staff_badge_style: Option<String>,
    review_mode: Option<String>,
    staff_badge_places: Option<Vec<String>>,
    queue_forecasts: Option<bool>,
    order_duration_mode: Option<String>,
    order_end_time: Option<bool>,
    #[serde(default)]
    reset_order_end_time: bool,
    compare_forecasts: Option<bool>,
    #[serde(default)]
    reset_building_forecasts: bool,
    show_shop_notice: Option<bool>,
    show_silo_notice: Option<bool>,
    show_forecast_notice: Option<bool>,
    confirm_queue_payment: Option<bool>,
    #[serde(default)]
    reset_dismissed_notices: bool,
}

async fn update_preferences_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Extension(accounts): Extension<AccountRepository>,
    Extension(claims): Extension<Claims>,
    payload: Body<UpdateThemePreferencesRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?;
    let look = database
        .change_look(
            user_id,
            &LookChange {
                theme: input.theme_key,
                keyboard_navigation: input.keyboard_navigation,
                sidebar_mode: input.sidebar_mode,
                sidebar_items: input.sidebar_items,
                notification_popup: input.notification_popup,
                keyboard_keys: input.keyboard_keys,
                theme_mode: input.theme_mode,
                motion: input.motion.or_else(|| {
                    let reduced = input.reduce_motion?;
                    Some(if reduced { "reduced" } else { "auto" }.to_string())
                }),
                high_contrast: input.high_contrast,
                page_header: input.page_header,
                backdrop: input.backdrop,
                floating_chat: input.floating_chat,
                chat_position: input.chat_position,
                chat_dock: input.chat_dock,
                chat_dock_width: input.chat_dock_width,
                chat_dock_height: input.chat_dock_height,
                chat_unread: input.chat_unread,
                chat_auto_scroll: input.chat_auto_scroll,
                dm_privacy: input.dm_privacy,
                show_staff_badge: input.show_staff_badge,
                staff_badge_style: input.staff_badge_style,
                review_mode: input.review_mode,
                staff_badge_places: input.staff_badge_places,
                queue_forecasts: input.queue_forecasts,
                order_duration_mode: input.order_duration_mode,
                order_end_time: input.order_end_time,
                reset_order_end_time: input.reset_order_end_time,
                compare_forecasts: input.compare_forecasts,
                reset_building_forecasts: input.reset_building_forecasts,
                show_shop_notice: input.show_shop_notice,
                show_silo_notice: input.show_silo_notice,
                show_forecast_notice: input.show_forecast_notice,
                confirm_queue_payment: input.confirm_queue_payment,
                reset_dismissed_notices: input.reset_dismissed_notices,
            },
        )
        .await
        .map_err(failed)?;
    let chat = chat_settings(&accounts, &database, &claims, &look).await;
    preferences(&database, user_id, look, chat).await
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
