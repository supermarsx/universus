//! How the site looks for one player: theme, helps for reading and own CSS.
//!
//! A theme is either one that everybody has, kept here, or a cosmetic that the
//! player owns and wears (COS-001). What is worn wins, so that the shop and this
//! page never disagree.

use crate::cosmetics::lock_player;
use crate::{Database, PremiumShopError};
use serde_json::{json, Value};
use tokio_postgres::Row;

fn default_keyboard_keys() -> Value {
    json!({"overview":"o","buildings":"b","research":"r","shipyard":"s","fleet":"f",
           "galaxy":"g","messages":"m","alliance":"a","chat":"c","leaderboard":"l",
           "defences":"d","missiles":"i","moons":"u","reports":"p","simulator":"t","notifications":"n",
           "marketplace":"k","achievements":"h","players":"y","shop":"w","matrix-shop":"x","vacation":"v"})
}

/// Both admin defaults and private maps must name each supported page exactly once.
pub(crate) fn valid_keyboard_keys(keys: &Value) -> bool {
    let Some(map) = keys.as_object() else {
        return false;
    };
    let defaults = default_keyboard_keys();
    let mut taken = std::collections::HashSet::new();
    map.len() == defaults.as_object().unwrap().len()
        && map.iter().all(|(page, key)| {
            defaults.get(page).is_some()
                && key.as_str().is_some_and(|s| {
                    s.is_empty()
                        || s.len() == 1
                            && s.bytes()
                                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                            && taken.insert(s.as_bytes()[0])
                })
        })
}

/// Themes that everybody has. The first is what an account starts with.
pub const FREE_THEMES: [&str; 8] = [
    "command",
    "polar",
    "ember",
    "verdant",
    "command-light",
    "polar-light",
    "ember-light",
    "verdant-light",
];

/// The first key is the single cosmetic sold in the Matrix shop. Its companion
/// is an appearance choice only, never a separate purchase or a free theme.
const THEME_PAIRS: [(&str, &str); 9] = [
    ("spring-dark", "spring-light"),
    ("summer-dark", "summer-light"),
    ("autumn-dark", "autumn-light"),
    ("winter-dark", "winter-light"),
    ("oled-dark", "oled-light"),
    ("terminal-dark", "terminal-light"),
    ("underground-dark", "underground-light"),
    ("heroes-dark", "heroes-light"),
    ("pop-dark", "pop-light"),
];

fn light_style(code: &str) -> Option<&'static str> {
    THEME_PAIRS
        .iter()
        .find(|(dark, _)| *dark == code)
        .map(|(_, light)| *light)
}

/// The browser applies the variant using this choice, independently of ownership.
pub const THEME_MODES: [&str; 5] = ["dark", "light", "auto", "planet", "local"];

pub const CHAT_POSITIONS: [&str; 2] = ["left", "right"];

pub const MAX_CUSTOM_CSS_BYTES: usize = 32 * 1024;

/// The choices of the player besides the theme. The first is what an account
/// starts with; `auto` follows the device, and the others hold whatever the
/// device asks for. The database allows the same words.
pub const PAGE_HEADERS: [&str; 3] = ["large", "small", "off"];
/// Everything that moves on the pages.
pub const MOTIONS: [&str; 3] = ["auto", "always", "reduced"];
/// Space behind the pages.
pub const BACKDROPS: [&str; 4] = ["auto", "normal", "weak", "off"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerLook {
    /// One of [`FREE_THEMES`], or an owned cosmetic or its light variant.
    pub theme: String,
    pub keyboard_navigation: bool,
    pub keyboard_navigation_allowed: bool,
    pub sidebar_allowed: bool,
    pub sidebar_mode: String,
    pub sidebar_items: Value,
    pub notification_popup: bool,
    pub notification_popup_allowed: bool,
    pub notification_popup_inherited: bool,
    pub keyboard_keys: Value,
    pub chat_dock_width: i16,
    pub chat_dock_height: i16,
    pub keyboard_defaults: Value,
    pub keyboard_inherited: bool,
    /// One of [`THEME_MODES`].
    pub theme_mode: String,
    pub theme_inherited: bool,
    /// Which palette of the site that is.
    pub style: String,
    /// One of [`MOTIONS`].
    pub motion: String,
    /// The player has chosen it, or said that it stays as it is.
    pub motion_asked: bool,
    pub high_contrast: bool,
    /// One of [`PAGE_HEADERS`].
    pub page_header: String,
    /// One of [`BACKDROPS`].
    pub backdrop: String,
    /// A missing choice follows the relevant global default.
    pub floating_chat: Option<bool>,
    pub chat_position: Option<String>,
    pub chat_dock: Option<[i16; 2]>,
    pub chat_unread: Option<bool>,
    pub chat_auto_scroll: Option<bool>,
    pub dm_privacy: String,
    pub show_staff_badge: bool,
    pub staff_badge_places: Vec<String>,
    pub staff_badge_style: String,
    pub review_mode: Option<String>,
    pub eligible_staff_role: Option<String>,
    pub eligible_staff_badge: Option<String>,
    pub queue_forecasts: bool,
    pub order_time_display: String,
    pub order_end_time: bool,
    pub order_end_time_override: Option<bool>,
    pub compare_forecasts: bool,
    pub show_shop_notice: bool,
    pub show_silo_notice: bool,
    pub show_forecast_notice: bool,
    pub confirm_queue_payment: bool,
    /// As the player typed it. It must pass the filter before anybody uses it.
    pub custom_css: String,
    pub custom_css_enabled: bool,
}

/// A theme that the player owns as a cosmetic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedTheme {
    pub code: String,
    pub name: String,
    pub description: String,
    pub style: String,
}

/// `None` leaves a value as it is.
#[derive(Debug, Clone, Default)]
pub struct LookChange {
    pub chat_dock: Option<[i16; 2]>,
    pub theme: Option<String>,
    pub keyboard_navigation: Option<bool>,
    pub sidebar_mode: Option<String>,
    pub sidebar_items: Option<Value>,
    /// Omitted keeps the current choice. An explicit null restores inheritance.
    pub notification_popup: Option<Option<bool>>,
    pub keyboard_keys: Option<Value>,
    pub chat_dock_width: Option<i16>,
    pub chat_dock_height: Option<i16>,
    pub theme_mode: Option<String>,
    /// Any value answers the question of [`PlayerLook::motion_asked`] as well.
    pub motion: Option<String>,
    pub high_contrast: Option<bool>,
    pub page_header: Option<String>,
    pub backdrop: Option<String>,
    pub floating_chat: Option<bool>,
    pub chat_position: Option<String>,
    pub chat_unread: Option<bool>,
    pub chat_auto_scroll: Option<bool>,
    pub dm_privacy: Option<String>,
    pub show_staff_badge: Option<bool>,
    pub staff_badge_style: Option<String>,
    pub review_mode: Option<String>,
    pub staff_badge_places: Option<Vec<String>>,
    pub queue_forecasts: Option<bool>,
    pub order_duration_mode: Option<String>,
    pub order_end_time: Option<bool>,
    pub reset_order_end_time: bool,
    pub compare_forecasts: Option<bool>,
    pub reset_building_forecasts: bool,
    pub show_shop_notice: Option<bool>,
    pub show_silo_notice: Option<bool>,
    pub show_forecast_notice: Option<bool>,
    pub confirm_queue_payment: Option<bool>,
    pub reset_dismissed_notices: bool,
}

fn read(row: Option<Row>) -> PlayerLook {
    let Some(row) = row else {
        return PlayerLook {
            keyboard_navigation: false,
            keyboard_navigation_allowed: false,
            sidebar_allowed: false,
            sidebar_mode: "fixed".into(),
            sidebar_items: json!({"hidden": [], "order": []}),
            notification_popup: true,
            notification_popup_allowed: false,
            notification_popup_inherited: true,
            keyboard_keys: default_keyboard_keys(),
            keyboard_defaults: default_keyboard_keys(),
            keyboard_inherited: true,
            theme: FREE_THEMES[0].to_string(),
            theme_mode: "dark".into(),
            theme_inherited: true,
            style: FREE_THEMES[0].to_string(),
            motion: MOTIONS[0].to_string(),
            motion_asked: false,
            high_contrast: false,
            page_header: PAGE_HEADERS[0].to_string(),
            backdrop: BACKDROPS[0].to_string(),
            floating_chat: None,
            chat_position: None,
            chat_dock: None,
            chat_dock_width: 0,
            chat_dock_height: 0,
            chat_unread: None,
            chat_auto_scroll: None,
            dm_privacy: "everyone".into(),
            show_staff_badge: false,
            staff_badge_places: ["global", "trade", "help", "alliance"]
                .map(String::from)
                .to_vec(),
            staff_badge_style: "role".into(),
            review_mode: None,
            eligible_staff_role: None,
            eligible_staff_badge: None,
            queue_forecasts: true,
            order_time_display: "duration".into(),
            order_end_time: false,
            order_end_time_override: None,
            compare_forecasts: true,
            show_shop_notice: true,
            show_silo_notice: true,
            show_forecast_notice: true,
            confirm_queue_payment: true,
            custom_css: String::new(),
            custom_css_enabled: false,
        };
    };
    let saved: Option<String> = row.get("theme_key");
    let theme_inherited = saved.is_none() && row.get::<_, Option<&str>>("worn").is_none();
    let free = saved.or_else(|| row.get("site_theme"));
    let free = free
        .filter(|key| FREE_THEMES.contains(&key.as_str()))
        .unwrap_or_else(|| FREE_THEMES[0].to_string());
    let worn: Option<String> = row.get("worn");
    let light = worn
        .as_deref()
        .and_then(light_style)
        .filter(|_| row.get("light_variant"));
    let theme = light
        .map(String::from)
        .or(worn)
        .unwrap_or_else(|| free.clone());
    let theme_mode = row
        .get::<_, Option<String>>("theme_mode")
        .unwrap_or_else(|| {
            if theme.ends_with("-light") {
                "light".into()
            } else {
                "dark".into()
            }
        });
    let keyboard_defaults = row
        .get::<_, Option<&str>>("keyboard_defaults")
        .and_then(|raw| serde_json::from_str(raw).ok())
        .filter(valid_keyboard_keys)
        .unwrap_or_else(default_keyboard_keys);
    let custom = row
        .get::<_, Option<Value>>("keyboard_keys")
        .filter(valid_keyboard_keys);
    let popup = row.get::<_, Option<bool>>("notification_popup");
    let sidebar_allowed = row.get("sidebar_allowed");
    PlayerLook {
        theme,
        sidebar_allowed,
        sidebar_items: if sidebar_allowed {
            row.get::<_, Option<Value>>("sidebar_items")
        } else {
            None
        }
        .unwrap_or_else(|| json!({"hidden": [], "order": []})),
        sidebar_mode: if sidebar_allowed {
            row.get("sidebar_mode")
        } else {
            "fixed".into()
        },
        keyboard_navigation: row.get("keyboard_navigation"),
        keyboard_navigation_allowed: row.get("keyboard_navigation_allowed"),
        notification_popup: popup.unwrap_or_else(|| row.get("notification_popup_default")),
        notification_popup_allowed: row.get("notification_popup_allowed"),
        notification_popup_inherited: popup.is_none(),
        keyboard_inherited: custom.is_none(),
        keyboard_keys: custom.unwrap_or_else(|| keyboard_defaults.clone()),
        keyboard_defaults,
        theme_mode,
        theme_inherited,
        style: light
            .map(String::from)
            .or_else(|| row.get("style"))
            .unwrap_or(free),
        motion: row.get("motion"),
        motion_asked: row.get("motion_asked"),
        high_contrast: row.get("high_contrast"),
        page_header: row.get("page_header"),
        backdrop: row.get("backdrop"),
        floating_chat: row.get("floating_chat"),
        chat_position: row.get("chat_position"),
        chat_dock_width: row.get("chat_dock_width"),
        chat_dock_height: row.get("chat_dock_height"),
        chat_dock: row
            .get::<_, Option<i16>>("chat_dock_x")
            .zip(row.get("chat_dock_y"))
            .map(|(x, y)| [x, y]),
        chat_unread: row.get("chat_unread"),
        chat_auto_scroll: row.get("chat_auto_scroll"),
        dm_privacy: row.get("dm_privacy"),
        show_staff_badge: row.get("show_staff_badge"),
        staff_badge_places: row.get("staff_badge_places"),
        staff_badge_style: row.get("staff_badge_style"),
        review_mode: row.get("review_mode"),
        eligible_staff_role: row.get("eligible_role"),
        eligible_staff_badge: row.get("eligible_badge"),
        queue_forecasts: row.get("queue_forecasts"),
        order_time_display: match row.get::<_, &str>("order_time_display") {
            "true" => "finish",
            "both" => "both",
            "total" => "total",
            _ => "duration",
        }
        .into(),
        order_end_time: row.get::<_, &str>("order_time_display") == "true",
        order_end_time_override: row.get("order_end_time_override"),
        compare_forecasts: row.get("compare_forecasts"),
        show_shop_notice: row.get("show_shop_notice"),
        show_silo_notice: row.get("show_silo_notice"),
        show_forecast_notice: row.get("show_forecast_notice"),
        confirm_queue_payment: row.get("confirm_queue_payment"),
        custom_css: row.get("custom_css"),
        custom_css_enabled: row.get("custom_css_enabled"),
    }
}

pub struct FloatingChat {
    pub allowed: bool,
    pub enabled: bool,
    pub position: String,
    pub unread: bool,
    pub auto_scroll_allowed: bool,
    pub auto_scroll: bool,
}

impl Database {
    /// Read all defaults from one snapshot on the global settings shard.
    pub async fn floating_chat(
        &self,
        look: &PlayerLook,
        local: &Database,
        universe: Option<i64>,
    ) -> Result<FloatingChat, PremiumShopError> {
        let overrides: Value = local
            .cosmetic_client()
            .await?
            .query_opt(
                "SELECT game_settings FROM universes WHERE id=$1",
                &[&universe],
            )
            .await?
            .map(|row| row.get(0))
            .unwrap_or_else(|| json!({}));
        let row = self.cosmetic_client().await?.query_one(
            "SELECT (SELECT COALESCE($1::jsonb ->> parameter_key, current_value) = 'true' FROM config_parameters WHERE parameter_key = 'chat.floating_enabled'),
                    (SELECT COALESCE($1::jsonb ->> parameter_key, current_value) = 'true' FROM config_parameters WHERE parameter_key = 'chat.floating_default'),
                    (SELECT COALESCE($1::jsonb ->> parameter_key, current_value) FROM config_parameters WHERE parameter_key = 'chat.floating_position'),
                    (SELECT COALESCE($1::jsonb ->> parameter_key, current_value) = 'true' FROM config_parameters WHERE parameter_key = 'chat.floating_unread'),
                    (SELECT COALESCE($1::jsonb ->> parameter_key, current_value) = 'true' FROM config_parameters WHERE parameter_key = 'chat.auto_scroll_enabled'),
                    (SELECT COALESCE($1::jsonb ->> parameter_key, current_value) = 'true' FROM config_parameters WHERE parameter_key = 'chat.auto_scroll_default')",
            &[&overrides],
        ).await?;
        Ok(FloatingChat {
            allowed: row.get::<_, Option<bool>>(0).unwrap_or(false),
            enabled: look.floating_chat.or_else(|| row.get(1)).unwrap_or(true),
            position: look
                .chat_position
                .clone()
                .or_else(|| row.get(2))
                .filter(|side| CHAT_POSITIONS.contains(&side.as_str()))
                .unwrap_or_else(|| "right".into()),
            unread: look.chat_unread.or_else(|| row.get(3)).unwrap_or(true),
            auto_scroll_allowed: row.get::<_, Option<bool>>(4).unwrap_or(false),
            auto_scroll: look.chat_auto_scroll.or_else(|| row.get(5)).unwrap_or(true),
        })
    }

    pub async fn player_look(&self, user_id: i32) -> Result<PlayerLook, PremiumShopError> {
        let row = self
            .cosmetic_client()
            .await?
            .query_opt(
                "SELECT look.theme_key, look.theme_mode, cosmetics.code AS worn, cosmetics.style,
                        (SELECT current_value FROM config_parameters WHERE parameter_key = 'branding.theme' AND retired_at IS NULL) AS site_theme,
                        COALESCE(owned.light_variant, FALSE) AS light_variant,
                        COALESCE(look.motion, 'auto') AS motion,
                        COALESCE(look.motion_asked, FALSE) AS motion_asked,
                        COALESCE(look.high_contrast, FALSE) AS high_contrast,
                        COALESCE(look.page_header, 'large') AS page_header,
                        COALESCE(look.backdrop, 'auto') AS backdrop,
                        COALESCE(look.keyboard_navigation, FALSE) AS keyboard_navigation,
                        desktop_sidebar_allowed(scope.game_settings) AS sidebar_allowed,
                        COALESCE(look.sidebar_mode, 'fixed') AS sidebar_mode,
                        look.sidebar_items,
                        look.notification_popup,
                        COALESCE(scope.game_settings ->> 'navigation.notification_popup_enabled',
                            (SELECT current_value FROM config_parameters WHERE parameter_key = 'navigation.notification_popup_enabled' AND retired_at IS NULL),
                            'true') = 'true' AS notification_popup_allowed,
                        COALESCE(scope.game_settings ->> 'navigation.notification_popup_default',
                            (SELECT current_value FROM config_parameters WHERE parameter_key = 'navigation.notification_popup_default' AND retired_at IS NULL),
                            'true') = 'true' AS notification_popup_default,
                        look.keyboard_keys,
                        COALESCE(scope.game_settings ->> 'navigation.keyboard_enabled',
                            (SELECT current_value FROM config_parameters WHERE parameter_key = 'navigation.keyboard_enabled' AND retired_at IS NULL),
                            'false') = 'true' AS keyboard_navigation_allowed,
                        COALESCE(scope.game_settings ->> 'navigation.keyboard_keys',
                            (SELECT current_value FROM config_parameters WHERE parameter_key = 'navigation.keyboard_keys' AND retired_at IS NULL)) AS keyboard_defaults,
                        COALESCE(look.chat_dock_width, 0::smallint) AS chat_dock_width,
                        COALESCE(look.chat_dock_height, 0::smallint) AS chat_dock_height,
                        look.floating_chat, look.chat_position, look.chat_dock_x, look.chat_dock_y, look.chat_unread, look.chat_auto_scroll,
                        COALESCE(look.dm_privacy, 'everyone') AS dm_privacy,
                        COALESCE(look.show_staff_badge, FALSE) AS show_staff_badge,
                        COALESCE(look.staff_badge_places, ARRAY['global','trade','help','alliance']) AS staff_badge_places,
                        COALESCE(look.staff_badge_style, 'role') AS staff_badge_style,
                        CASE WHEN cardinality(staff_review_permissions(users.id, users.universe_id)) > 0
                             THEN COALESCE(look.review_mode, 'normal') END AS review_mode,
                        eligible_staff_role(users.id) AS eligible_role,
                        eligible_staff_badge(users.id) AS eligible_badge,
                        look.order_end_time AS order_end_time_override,
                        COALESCE(look.order_duration_mode, look.order_end_time::text,
                            scope.game_settings ->> 'buildings.order_end_time',
                            (SELECT current_value FROM config_parameters WHERE parameter_key = 'buildings.order_end_time'),
                            'false') AS order_time_display,
                        COALESCE(look.queue_forecasts,
                            (scope.game_settings ->> 'buildings.queue_forecasts') = 'true',
                            (SELECT current_value = 'true' FROM config_parameters WHERE parameter_key = 'buildings.queue_forecasts'),
                            TRUE) AS queue_forecasts,
                        COALESCE(look.compare_forecasts,
                            (scope.game_settings ->> 'buildings.compare_forecasts') = 'true',
                            (SELECT current_value = 'true' FROM config_parameters WHERE parameter_key = 'buildings.compare_forecasts'),
                            TRUE) AS compare_forecasts,
                        COALESCE(look.show_shop_notice, TRUE) AS show_shop_notice,
                        COALESCE(look.show_silo_notice, TRUE) AS show_silo_notice,
                        COALESCE(look.show_forecast_notice,
                            (scope.game_settings ->> 'buildings.forecast_notice') = 'true',
                            (SELECT current_value = 'true' FROM config_parameters WHERE parameter_key = 'buildings.forecast_notice'),
                            TRUE) AS show_forecast_notice,
                        COALESCE(look.confirm_queue_payment,
                            (scope.game_settings ->> 'buildings.confirm_queue_payment') = 'true',
                            (SELECT current_value = 'true' FROM config_parameters WHERE parameter_key = 'buildings.confirm_queue_payment'),
                            TRUE) AS confirm_queue_payment,
                        COALESCE(look.custom_css, '') AS custom_css,
                        COALESCE(look.custom_css_enabled, FALSE) AS custom_css_enabled
                 FROM users
                 LEFT JOIN universes AS scope ON scope.id = users.universe_id
                 LEFT JOIN theme_preferences AS look ON look.user_id = users.id
                 LEFT JOIN player_cosmetics AS owned
                        ON owned.user_id = users.id AND owned.kind = 'theme' AND owned.worn
                 LEFT JOIN cosmetics ON cosmetics.code = owned.cosmetic_code
                 WHERE users.id = $1",
                &[&user_id],
            )
            .await?;
        Ok(read(row))
    }

    pub async fn owned_themes(&self, user_id: i32) -> Result<Vec<OwnedTheme>, PremiumShopError> {
        Ok(self
            .cosmetic_client()
            .await?
            .query(
                "SELECT cosmetics.code, cosmetics.name, cosmetics.description, cosmetics.style
                 FROM player_cosmetics AS owned
                 JOIN cosmetics ON cosmetics.code = owned.cosmetic_code
                 WHERE owned.user_id = $1 AND owned.kind = 'theme'
                 ORDER BY cosmetics.position, cosmetics.code",
                &[&user_id],
            )
            .await?
            .iter()
            .flat_map(|row| {
                let dark = OwnedTheme {
                    code: row.get("code"),
                    name: row.get("name"),
                    description: row.get("description"),
                    style: row.get("style"),
                };
                let light = light_style(&dark.code).map(|key| OwnedTheme {
                    code: key.to_string(),
                    style: key.to_string(),
                    name: dark.name.clone(),
                    description: dark.description.clone(),
                });
                std::iter::once(dark).chain(light)
            })
            .collect())
    }

    /// Refuses a theme that is neither free nor owned, and an unknown choice.
    pub async fn change_look(
        &self,
        user_id: i32,
        change: &LookChange,
    ) -> Result<PlayerLook, PremiumShopError> {
        if change.keyboard_keys.as_ref().is_some_and(|keys| {
            !keys.as_object().is_some_and(|m| m.is_empty()) && !valid_keyboard_keys(keys)
        }) {
            return Err(PremiumShopError::Invalid("look"));
        }
        match (change.chat_dock_width, change.chat_dock_height) {
            (None, None) | (Some(0), Some(0)) | (Some(240..=4096), Some(240..=4096)) => {}
            _ => return Err(PremiumShopError::Invalid("look")),
        }
        if let Some(point) = change.chat_dock {
            if change.chat_position.is_some() || point.iter().any(|axis| !(0..=1000).contains(axis))
            {
                return Err(PremiumShopError::Invalid("look"));
            }
        }
        for (chosen, known) in [
            (&change.order_duration_mode, ["both", "total"].as_slice()),
            (&change.theme_mode, THEME_MODES.as_slice()),
            (&change.sidebar_mode, ["fixed", "manual", "auto"].as_slice()),
            (&change.page_header, PAGE_HEADERS.as_slice()),
            (&change.motion, MOTIONS.as_slice()),
            (&change.backdrop, BACKDROPS.as_slice()),
            (&change.chat_position, CHAT_POSITIONS.as_slice()),
            (
                &change.dm_privacy,
                ["everyone", "alliance", "nobody"].as_slice(),
            ),
        ] {
            if chosen
                .as_deref()
                .is_some_and(|chosen| !known.contains(&chosen))
            {
                return Err(PremiumShopError::Invalid("look"));
            }
        }
        let mut client = self.cosmetic_client().await?;
        let transaction = client.transaction().await?;
        lock_player(&transaction, user_id).await?;
        let needs_sidebar = matches!(change.sidebar_mode.as_deref(), Some("manual" | "auto"))
            || change
                .sidebar_items
                .as_ref()
                .is_some_and(|items| items != &json!({"hidden":[],"order":[]}));
        if (needs_sidebar || change.sidebar_items.is_some())
            && !transaction
                .query_one(
                    "SELECT (NOT $2::boolean OR desktop_sidebar_allowed(scope.game_settings))
                        AND ($3::jsonb IS NULL OR valid_sidebar_items($3))
                     FROM users JOIN universes scope ON users.universe_id=scope.id
                     WHERE users.id=$1",
                    &[&user_id, &needs_sidebar, &change.sidebar_items],
                )
                .await?
                .get::<_, bool>(0)
        {
            return Err(PremiumShopError::Invalid("look"));
        }
        if let Some(places) = &change.staff_badge_places {
            if places.len() > 7
                || places.iter().enumerate().any(|(i, place)| {
                    !matches!(
                        place.as_str(),
                        "global"
                            | "trade"
                            | "help"
                            | "alliance"
                            | "profile"
                            | "leaderboard"
                            | "messages"
                    ) || places[..i].contains(place)
                })
            {
                return Err(PremiumShopError::Invalid("look"));
            }
        }
        if !matches!(
            change.staff_badge_style.as_deref(),
            None | Some("role" | "group" | "staff")
        ) {
            return Err(PremiumShopError::Invalid("look"));
        }
        if let Some(mode) = change.review_mode.as_deref() {
            if !matches!(mode, "off" | "normal" | "highlight")
                || !transaction
                    .query_one(
                        "SELECT cardinality(staff_review_permissions(id, universe_id)) > 0 FROM users WHERE id = $1",
                        &[&user_id],
                    )
                    .await?
                    .get::<_, bool>(0)
            {
                return Err(PremiumShopError::Invalid("look"));
            }
        }
        if (change.show_staff_badge == Some(true)
            || change.staff_badge_places.is_some()
            || change.staff_badge_style.is_some())
            && !transaction
                .query_one("SELECT eligible_staff_badge($1) IS NOT NULL", &[&user_id])
                .await?
                .get::<_, bool>(0)
        {
            return Err(PremiumShopError::Invalid("look"));
        }
        let free = change
            .theme
            .as_deref()
            .filter(|theme| FREE_THEMES.contains(theme));
        if let Some(choice) = change.theme.as_deref() {
            // Validate ownership and the purchase factor on the paid item for either choice.
            let theme = THEME_PAIRS
                .iter()
                .find(|(_, light)| *light == choice)
                .map_or(choice, |(dark, _)| *dark);
            let light = theme != choice;
            if free.is_none()
                && crate::cosmetics::wearable_kind(&transaction, user_id, theme)
                    .await?
                    .as_deref()
                    != Some("theme")
            {
                return Err(PremiumShopError::NotFound("theme"));
            }
            // First off, then on: only one may be worn at any moment.
            transaction
                .execute(
                    "UPDATE player_cosmetics SET worn = FALSE
                     WHERE user_id = $1 AND kind = 'theme' AND worn AND cosmetic_code <> $2",
                    &[&user_id, &theme],
                )
                .await?;
            transaction
                .execute(
                    "UPDATE player_cosmetics SET worn = TRUE, light_variant = $3
                     WHERE user_id = $1 AND kind = 'theme' AND cosmetic_code = $2
                       AND (NOT worn OR light_variant <> $3)",
                    &[&user_id, &theme, &light],
                )
                .await?;
        }
        transaction
            .execute(
                // `reduce_motion` is what a program of the version before reads.
                "INSERT INTO theme_preferences
                    (user_id, theme_key, motion, motion_asked, reduce_motion, high_contrast,
                     page_header, backdrop, floating_chat, chat_position, chat_unread, chat_auto_scroll,
                     queue_forecasts, compare_forecasts, dm_privacy, show_staff_badge, show_forecast_notice, theme_mode, show_silo_notice, chat_dock_x, chat_dock_y, show_shop_notice, keyboard_navigation, keyboard_keys,
                     chat_dock_width, chat_dock_height, staff_badge_places, staff_badge_style, review_mode, notification_popup, sidebar_mode, sidebar_items, order_end_time, confirm_queue_payment, order_duration_mode)
                 VALUES ($1, COALESCE($2::TEXT, (SELECT NULLIF(current_value, '') FROM config_parameters
                         WHERE parameter_key = 'branding.theme' AND retired_at IS NULL), 'command'), COALESCE($3::TEXT, 'auto'),
                         $3::TEXT IS NOT NULL, COALESCE($3::TEXT = 'reduced', FALSE),
                         COALESCE($4::BOOLEAN, FALSE), COALESCE($5::TEXT, 'large'),
                         COALESCE($6::TEXT, 'auto'), $7::BOOLEAN, $8::TEXT, $9::BOOLEAN, $10::BOOLEAN,
                         CASE WHEN NOT $13::BOOLEAN THEN $11::BOOLEAN END,
                         CASE WHEN NOT $13::BOOLEAN THEN $12::BOOLEAN END,
                         COALESCE($14::TEXT, 'everyone'), COALESCE($15::BOOLEAN, FALSE),
                         CASE WHEN NOT $17::BOOLEAN THEN $16::BOOLEAN END, $18::TEXT,
                         $17 OR COALESCE($19::BOOLEAN, TRUE), $20::SMALLINT, $21::SMALLINT,
                         $17 OR COALESCE($22::BOOLEAN, TRUE),
                         COALESCE($23::BOOLEAN, FALSE), COALESCE($24::JSONB, '{}'::JSONB),
                         COALESCE($25::SMALLINT, 0), COALESCE($26::SMALLINT, 0),
                         COALESCE($27::TEXT[], ARRAY['global','trade','help','alliance']),
                         COALESCE($28::TEXT, 'role'), COALESCE($29::TEXT, 'normal'), $30::BOOLEAN,
                         COALESCE($32::TEXT, 'fixed'),
                         COALESCE($33::JSONB, jsonb_build_object('hidden','[]'::jsonb,'order','[]'::jsonb)),
                         CASE WHEN NOT $35::BOOLEAN THEN $34::BOOLEAN END, CASE WHEN NOT $17 THEN $36::BOOLEAN END,
                         CASE WHEN NOT $35 THEN $37::TEXT END)
                 ON CONFLICT (user_id) DO UPDATE SET
                    confirm_queue_payment = CASE WHEN $17 THEN NULLIF(theme_preferences.confirm_queue_payment, FALSE)
                                                 ELSE COALESCE($36, theme_preferences.confirm_queue_payment) END,
                    order_duration_mode = CASE WHEN $35 OR $34 IS NOT NULL THEN EXCLUDED.order_duration_mode
                                               ELSE theme_preferences.order_duration_mode END,
                    order_end_time = CASE WHEN NOT $35 THEN COALESCE($34, theme_preferences.order_end_time) END,
                    sidebar_items = COALESCE($33, theme_preferences.sidebar_items),
                    sidebar_mode = COALESCE($32, theme_preferences.sidebar_mode),
                    notification_popup = CASE WHEN $31::BOOLEAN THEN EXCLUDED.notification_popup
                                              ELSE theme_preferences.notification_popup END,
                    chat_dock_width = COALESCE($25, theme_preferences.chat_dock_width),
                    chat_dock_height = COALESCE($26, theme_preferences.chat_dock_height),
                    keyboard_navigation = COALESCE($23, theme_preferences.keyboard_navigation),
                    keyboard_keys = COALESCE($24, theme_preferences.keyboard_keys),
                    theme_key = COALESCE($2::TEXT, theme_preferences.theme_key),
                    theme_mode = COALESCE($18, theme_preferences.theme_mode),
                    motion = COALESCE($3::TEXT, theme_preferences.motion),
                    motion_asked = theme_preferences.motion_asked OR $3::TEXT IS NOT NULL,
                    reduce_motion = COALESCE($3::TEXT = 'reduced',
                                             theme_preferences.reduce_motion),
                    high_contrast = COALESCE($4::BOOLEAN, theme_preferences.high_contrast),
                    page_header = COALESCE($5::TEXT, theme_preferences.page_header),
                    backdrop = COALESCE($6::TEXT, theme_preferences.backdrop),
                    floating_chat = COALESCE($7::BOOLEAN, theme_preferences.floating_chat),
                    chat_position = COALESCE($8::TEXT, theme_preferences.chat_position),
                    chat_dock_x = CASE WHEN $8 IS NULL THEN COALESCE($20,theme_preferences.chat_dock_x) END,
                    chat_dock_y = CASE WHEN $8 IS NULL THEN COALESCE($21,theme_preferences.chat_dock_y) END,
                    chat_unread = COALESCE($9::BOOLEAN, theme_preferences.chat_unread),
                    chat_auto_scroll = COALESCE($10::BOOLEAN, theme_preferences.chat_auto_scroll),
                    dm_privacy = COALESCE($14, theme_preferences.dm_privacy),
                    show_staff_badge = COALESCE($15, theme_preferences.show_staff_badge),
                    review_mode = COALESCE($29, theme_preferences.review_mode),
                    staff_badge_style = COALESCE($28, theme_preferences.staff_badge_style),
                    staff_badge_places = COALESCE($27, theme_preferences.staff_badge_places),
                    show_shop_notice = $17 OR COALESCE($22, theme_preferences.show_shop_notice),
                    show_silo_notice = $17 OR COALESCE($19, theme_preferences.show_silo_notice),
                    show_forecast_notice = CASE WHEN $17 THEN NULLIF(theme_preferences.show_forecast_notice, FALSE)
                                                ELSE COALESCE($16, theme_preferences.show_forecast_notice) END,
                    queue_forecasts = CASE WHEN NOT $13 THEN COALESCE($11, theme_preferences.queue_forecasts) END,
                    compare_forecasts = CASE WHEN NOT $13 THEN COALESCE($12, theme_preferences.compare_forecasts) END",
                &[
                    &user_id,
                    &free,
                    &change.motion,
                    &change.high_contrast,
                    &change.page_header,
                    &change.backdrop,
                    &change.floating_chat,
                    &change.chat_position,
                    &change.chat_unread,
                    &change.chat_auto_scroll,
                    &change.queue_forecasts,
                    &change.compare_forecasts,
                    &change.reset_building_forecasts,
                    &change.dm_privacy,
                    &change.show_staff_badge,
                    &change.show_forecast_notice,
                    &change.reset_dismissed_notices,
                    &change.theme_mode,
                    &change.show_silo_notice,
                    &change.chat_dock.map(|p|p[0]),
                    &change.chat_dock.map(|p|p[1]),
                    &change.show_shop_notice,
                    &change.keyboard_navigation,
                    &change.keyboard_keys,
                    &change.chat_dock_width,
                    &change.chat_dock_height,
                    &change.staff_badge_places,
                    &change.staff_badge_style,
                    &change.review_mode,
                    &change.notification_popup.flatten(),
                    &change.notification_popup.is_some(),
                    &change.sidebar_mode,
                    &change.sidebar_items,
                    &change.order_duration_mode.as_ref().map(|_| false).or(change.order_end_time),
                    &change.reset_order_end_time,
                    &change.confirm_queue_payment,
                    &change.order_duration_mode,
                ],
            )
            .await?;
        transaction.commit().await?;
        drop(client);
        self.player_look(user_id).await
    }

    /// Keeps the text as it is. An empty one is switched off.
    pub async fn save_custom_css(
        &self,
        user_id: i32,
        css: &str,
        enabled: bool,
    ) -> Result<PlayerLook, PremiumShopError> {
        if css.len() > MAX_CUSTOM_CSS_BYTES || css.contains('\0') {
            return Err(PremiumShopError::Invalid("css"));
        }
        let enabled = enabled && !css.trim().is_empty();
        let mut client = self.cosmetic_client().await?;
        let transaction = client.transaction().await?;
        lock_player(&transaction, user_id).await?;
        transaction
            .execute(
                "INSERT INTO theme_preferences
                    (user_id, custom_css, custom_css_enabled, custom_css_updated_at, theme_key)
                 VALUES ($1, NULLIF($2::TEXT, ''), $3, LOCALTIMESTAMP, COALESCE(
                     (SELECT NULLIF(current_value, '') FROM config_parameters
                      WHERE parameter_key = 'branding.theme' AND retired_at IS NULL), 'command'))
                 ON CONFLICT (user_id) DO UPDATE SET
                    custom_css = EXCLUDED.custom_css,
                    custom_css_enabled = EXCLUDED.custom_css_enabled,
                    custom_css_updated_at = EXCLUDED.custom_css_updated_at",
                &[&user_id, &css, &enabled],
            )
            .await?;
        transaction.commit().await?;
        drop(client);
        self.player_look(user_id).await
    }
}
