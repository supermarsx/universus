//! Universe registry, delegated to `game_universe::UniverseManager`.

use game_universe::{UniverseManager, UniverseSettings};

use super::{iso_now, AppState};

#[derive(Clone)]
pub struct UniverseSnapshot {
    pub id: i64,
    pub name: String,
    pub speed: i32,
    pub registration_open: bool,
}

pub(super) fn seeded_manager() -> UniverseManager {
    // Seed the universe manager with the two default universes.
    // Uses with_starting_id(101) so the next auto-assigned ID is 101,
    // matching the legacy behavior that tests rely on (assert >= 101).
    let mut universe_mgr = UniverseManager::with_starting_id(101);
    universe_mgr.insert(game_universe::Universe {
        id: 1,
        settings: UniverseSettings {
            name: "Andromeda".to_string(),
            speed_factor: 4,
            ..game_universe::default_settings()
        },
        status: game_universe::UniverseStatus::Creating,
        player_count: 0,
        created_at: iso_now(),
        started_at: None,
        closed_at: None,
    });
    universe_mgr.insert(game_universe::Universe {
        id: 2,
        settings: UniverseSettings {
            name: "Pegasus".to_string(),
            speed_factor: 6,
            ..game_universe::default_settings()
        },
        status: game_universe::UniverseStatus::Creating,
        player_count: 0,
        created_at: iso_now(),
        started_at: None,
        closed_at: None,
    });
    universe_mgr
}

impl AppState {
    pub fn list_universes(&self) -> Vec<UniverseSnapshot> {
        let universe_mgr = self.universe_inner.lock().expect("app state poisoned");
        let mut universes = universe_mgr
            .list_universes()
            .into_iter()
            .map(universe_to_snapshot)
            .collect::<Vec<_>>();
        universes.sort_by_key(|universe| universe.id);
        universes
    }

    pub fn get_universe(&self, id: i64) -> Option<UniverseSnapshot> {
        let universe_mgr = self.universe_inner.lock().expect("app state poisoned");
        universe_mgr.get_universe(id).map(universe_to_snapshot)
    }

    pub fn create_universe(
        &self,
        name: &str,
        speed: i32,
        registration_open: bool,
    ) -> UniverseSnapshot {
        let mut universe_mgr = self.universe_inner.lock().expect("app state poisoned");
        let settings = UniverseSettings {
            name: name.to_string(),
            speed_factor: speed,
            ..game_universe::default_settings()
        };
        let universe = universe_mgr.create_universe(settings);
        let _ = registration_open; // The domain crate doesn't track this separately;
                                   // registration is implied by Online status.
        universe_to_snapshot(&universe)
    }
}

/// Convert a `game_universe::Universe` to our snapshot type.
fn universe_to_snapshot(universe: &game_universe::Universe) -> UniverseSnapshot {
    UniverseSnapshot {
        id: universe.id,
        name: universe.settings.name.clone(),
        speed: universe.settings.speed_factor,
        registration_open: matches!(
            universe.status,
            game_universe::UniverseStatus::Online | game_universe::UniverseStatus::Creating
        ),
    }
}
