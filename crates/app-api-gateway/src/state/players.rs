//! Per-player process state: resources, queues and blocks.

use std::collections::HashMap;

use super::themes::ThemeState;
use super::AppState;

#[derive(Default)]
pub(super) struct GameState {
    players: HashMap<String, PlayerState>,
}

pub(super) struct PlayerState {
    resources: PlayerResources,
    player_blocks: Vec<PlayerBlockRecord>,
    pub(super) theme: ThemeState,
}

struct PlayerBlockRecord {
    blocked_user_id: i64,
    username: String,
    scope: String,
    reason: Option<String>,
}

#[derive(Clone)]
pub struct PlayerResources {
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    pub dark_matter: i64,
}

#[derive(Clone)]
pub struct PlayerBlock {
    pub blocked_user_id: i64,
    pub username: String,
    pub scope: String,
    pub reason: Option<String>,
}

impl AppState {
    pub fn account_resources(&self, player_key: &str) -> PlayerResources {
        let mut game_state = self.inner.lock().expect("app state poisoned");
        let player = player_mut(&mut game_state, player_key);
        player.resources.clone()
    }

    pub fn list_player_blocks(&self, player_key: &str) -> Vec<PlayerBlock> {
        let mut game_state = self.inner.lock().expect("app state poisoned");
        let player = player_mut(&mut game_state, player_key);
        player
            .player_blocks
            .iter()
            .map(|entry| PlayerBlock {
                blocked_user_id: entry.blocked_user_id,
                username: entry.username.clone(),
                scope: entry.scope.clone(),
                reason: entry.reason.clone(),
            })
            .collect()
    }

    pub fn add_player_block(
        &self,
        player_key: &str,
        blocked_user_id: i64,
        username: &str,
        scope: &str,
        reason: Option<String>,
    ) -> Result<PlayerBlock, &'static str> {
        if blocked_user_id <= 0 {
            return Err("User not found");
        }
        if username.trim().is_empty() {
            return Err("User not found");
        }
        if username.eq_ignore_ascii_case("Commander") {
            return Err("You cannot block yourself");
        }

        let normalized_scope = match scope {
            "all" | "chat" | "messages" => scope,
            _ => "all",
        };

        let mut game_state = self.inner.lock().expect("app state poisoned");
        let player = player_mut(&mut game_state, player_key);
        if let Some(existing) = player
            .player_blocks
            .iter_mut()
            .find(|entry| entry.blocked_user_id == blocked_user_id)
        {
            existing.scope = normalized_scope.to_string();
            existing.reason = reason.clone();
            existing.username = username.to_string();
        } else {
            player.player_blocks.push(PlayerBlockRecord {
                blocked_user_id,
                username: username.to_string(),
                scope: normalized_scope.to_string(),
                reason: reason.clone(),
            });
        }

        Ok(PlayerBlock {
            blocked_user_id,
            username: username.to_string(),
            scope: normalized_scope.to_string(),
            reason,
        })
    }

    pub fn remove_player_block(
        &self,
        player_key: &str,
        target_identifier: &str,
    ) -> Result<(), &'static str> {
        let mut game_state = self.inner.lock().expect("app state poisoned");
        let player = player_mut(&mut game_state, player_key);

        let original_len = player.player_blocks.len();
        if let Ok(target_id) = target_identifier.parse::<i64>() {
            player
                .player_blocks
                .retain(|entry| entry.blocked_user_id != target_id);
        } else {
            player
                .player_blocks
                .retain(|entry| !entry.username.eq_ignore_ascii_case(target_identifier));
        }

        if player.player_blocks.len() == original_len {
            Err("Block not found")
        } else {
            Ok(())
        }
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
            player_blocks: Vec::new(),
            theme: ThemeState::default(),
        }
    }
}
