//! Per-player process state: resources and theme.

use std::collections::HashMap;

use super::themes::ThemeState;
use super::AppState;

#[derive(Default)]
pub(super) struct GameState {
    players: HashMap<String, PlayerState>,
}

pub(super) struct PlayerState {
    resources: PlayerResources,
    pub(super) theme: ThemeState,
}

#[derive(Clone)]
pub struct PlayerResources {
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    pub dark_matter: i64,
}

impl AppState {
    pub fn account_resources(&self, player_key: &str) -> PlayerResources {
        let mut game_state = self.inner.lock().expect("app state poisoned");
        let player = player_mut(&mut game_state, player_key);
        player.resources.clone()
    }
}

pub(super) fn player_mut<'a>(
    game_state: &'a mut GameState,
    player_key: &str,
) -> &'a mut PlayerState {
    game_state
        .players
        .entry(player_key.to_string())
        .or_default()
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            resources: PlayerResources {
                metal: 125_000,
                crystal: 94_500,
                deuterium: 40_250,
                dark_matter: 1_500,
            },
            theme: ThemeState::default(),
        }
    }
}
