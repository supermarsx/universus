//! Per-player process state: the theme.

use std::collections::HashMap;

use super::themes::ThemeState;

#[derive(Default)]
pub(super) struct GameState {
    players: HashMap<String, PlayerState>,
}

#[derive(Default)]
pub(super) struct PlayerState {
    pub(super) theme: ThemeState,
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
