//! Theme preferences and custom CSS, held inside each player's process state.

use super::players::player_mut;
use super::AppState;

pub(super) struct ThemeState {
    preferences: ThemePreferencesRecord,
    custom_css: String,
}

struct ThemePreferencesRecord {
    theme_key: String,
    reduce_motion: bool,
    high_contrast: bool,
}

#[derive(Clone)]
pub struct ThemePreferences {
    pub theme_key: String,
    pub reduce_motion: bool,
    pub high_contrast: bool,
}

impl AppState {
    pub fn theme_preferences(&self, player_key: &str) -> ThemePreferences {
        let mut game_state = self.inner.lock().expect("app state poisoned");
        let player = player_mut(&mut game_state, player_key);
        ThemePreferences {
            theme_key: player.theme.preferences.theme_key.clone(),
            reduce_motion: player.theme.preferences.reduce_motion,
            high_contrast: player.theme.preferences.high_contrast,
        }
    }

    pub fn update_theme_preferences(
        &self,
        player_key: &str,
        theme_key: Option<String>,
        reduce_motion: Option<bool>,
        high_contrast: Option<bool>,
    ) -> ThemePreferences {
        let mut game_state = self.inner.lock().expect("app state poisoned");
        let player = player_mut(&mut game_state, player_key);

        if let Some(theme_key) = theme_key {
            if !theme_key.trim().is_empty() {
                player.theme.preferences.theme_key = theme_key;
            }
        }
        if let Some(reduce_motion) = reduce_motion {
            player.theme.preferences.reduce_motion = reduce_motion;
        }
        if let Some(high_contrast) = high_contrast {
            player.theme.preferences.high_contrast = high_contrast;
        }

        ThemePreferences {
            theme_key: player.theme.preferences.theme_key.clone(),
            reduce_motion: player.theme.preferences.reduce_motion,
            high_contrast: player.theme.preferences.high_contrast,
        }
    }

    pub fn user_custom_css(&self, player_key: &str) -> String {
        let mut game_state = self.inner.lock().expect("app state poisoned");
        let player = player_mut(&mut game_state, player_key);
        player.theme.custom_css.clone()
    }

    pub fn update_user_custom_css(&self, player_key: &str, css: String) -> String {
        let mut game_state = self.inner.lock().expect("app state poisoned");
        let player = player_mut(&mut game_state, player_key);
        player.theme.custom_css = css;
        player.theme.custom_css.clone()
    }
}

impl Default for ThemeState {
    fn default() -> Self {
        Self {
            preferences: ThemePreferencesRecord {
                theme_key: "default".to_string(),
                reduce_motion: false,
                high_contrast: false,
            },
            custom_css: String::new(),
        }
    }
}
