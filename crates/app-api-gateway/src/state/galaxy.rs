//! Galaxy map, delegated to `game_galaxy::GalaxyStore`.

use game_galaxy::{GalaxyConfig, GalaxyStore};

use super::AppState;

const PLANET_VISUAL_VERSION: &str = "game-planet-visuals@0.1.0";
const NEW_TERRA_VISUAL_SEED: u64 = 0x5EED_1208_0001;

#[derive(Clone)]
pub struct GalaxyOverviewSnapshot {
    pub galaxy: i32,
    pub systems: i32,
    pub active_players: i32,
}

#[derive(Clone)]
pub struct GalaxySystemViewSnapshot {
    pub galaxy: i32,
    pub system: i32,
    pub slots: Vec<GalaxySlotSnapshot>,
}

#[derive(Clone)]
pub struct GalaxySlotSnapshot {
    pub position: i32,
    pub occupant: String,
    pub status: String,
    pub planet_name: Option<String>,
    pub moon_id: Option<i64>,
    pub debris_metal: i64,
    pub debris_crystal: i64,
    pub alliance_tag: Option<String>,
    pub is_inactive: bool,
    pub is_vacation: bool,
    pub is_banned: bool,
    pub icon_url: Option<String>,
    pub visual_seed: Option<u64>,
    pub visual_version: Option<String>,
}

pub(super) fn seeded_store() -> GalaxyStore {
    // Build the galaxy store with seed NPC planets for immersion.
    let mut galaxy_store = GalaxyStore::new(GalaxyConfig::default());
    // Place a few known player planets
    let _ = galaxy_store.place_planet((1, 120, 8), 21, 501, "Commander Alpha", "New Terra");
    let _ = galaxy_store.place_planet((1, 120, 4), 22, 502, "Star Lord", "Helios");
    let _ = galaxy_store.place_planet((2, 50, 3), 23, 503, "Nova Pilot", "Kepler");
    // Seed some NPC planets for galaxy exploration feel
    game_galaxy::generate_npc_planets(&mut galaxy_store, 100, 42);
    galaxy_store
}

impl AppState {
    /// Returns a summary of every galaxy showing total systems and active
    /// (occupied) player count.
    pub fn galaxy_overview(&self) -> Vec<GalaxyOverviewSnapshot> {
        let galaxy_store = self.galaxy_inner.lock().expect("app state poisoned");
        let config = &galaxy_store.config;
        let mut result = Vec::with_capacity(config.max_galaxies as usize);
        for g in 1..=config.max_galaxies {
            // Count unique non-NPC players in this galaxy by scanning all
            // systems. NPC planets have player_id == 0.
            let mut player_ids = std::collections::HashSet::new();
            for s in 1..=config.max_systems {
                let view = galaxy_store.get_system_view(g, s);
                for pos in &view.positions {
                    if let Some(pid) = pos.player_id {
                        if pid > 0 {
                            player_ids.insert(pid);
                        }
                    }
                }
            }
            result.push(GalaxyOverviewSnapshot {
                galaxy: g,
                systems: config.max_systems,
                active_players: player_ids.len() as i32,
            });
        }
        result
    }

    /// Returns the full system view (all 15 positions) for the given
    /// galaxy and system coordinates.
    pub fn galaxy_system_view(
        &self,
        galaxy: i32,
        system: i32,
    ) -> Result<GalaxySystemViewSnapshot, String> {
        let galaxy_store = self.galaxy_inner.lock().expect("app state poisoned");
        game_galaxy::validate_coordinates(galaxy, system, 1, &galaxy_store.config)
            .map_err(|e| e.to_string())?;

        let view = galaxy_store.get_system_view(galaxy, system);
        Ok(GalaxySystemViewSnapshot {
            galaxy: view.galaxy,
            system: view.system,
            slots: view
                .positions
                .into_iter()
                .map(galaxy_position_to_slot)
                .collect(),
        })
    }

    /// Returns a single position in the galaxy.
    pub fn galaxy_position(
        &self,
        galaxy: i32,
        system: i32,
        position: i32,
    ) -> Result<GalaxySlotSnapshot, String> {
        let galaxy_store = self.galaxy_inner.lock().expect("app state poisoned");
        game_galaxy::validate_coordinates(galaxy, system, position, &galaxy_store.config)
            .map_err(|e| e.to_string())?;

        let pos = galaxy_store
            .get_position(galaxy, system, position)
            .cloned()
            .unwrap_or(game_galaxy::GalaxyPosition {
                galaxy,
                system,
                position,
                planet_id: None,
                player_id: None,
                player_name: None,
                planet_name: None,
                moon_id: None,
                debris_metal: 0,
                debris_crystal: 0,
                is_inactive: false,
                is_vacation: false,
                is_banned: false,
                alliance_tag: None,
            });
        Ok(galaxy_position_to_slot(pos))
    }
}

/// Convert a `game_galaxy::GalaxyPosition` to our slot snapshot type.
fn galaxy_position_to_slot(pos: game_galaxy::GalaxyPosition) -> GalaxySlotSnapshot {
    let visual = galaxy_slot_visual_metadata(&pos);
    let (occupant, status) = match pos.player_name.as_deref() {
        Some(name) if pos.player_id == Some(0) => (format!("NPC: {}", name), "npc".to_string()),
        Some(name) => (name.to_string(), "active".to_string()),
        None => ("Unoccupied".to_string(), "empty".to_string()),
    };
    // Overlay status flags.
    let status = if pos.is_banned {
        "banned".to_string()
    } else if pos.is_vacation {
        "vacation".to_string()
    } else if pos.is_inactive {
        "inactive".to_string()
    } else {
        status
    };
    GalaxySlotSnapshot {
        position: pos.position,
        occupant,
        status,
        planet_name: pos.planet_name,
        moon_id: pos.moon_id,
        debris_metal: pos.debris_metal,
        debris_crystal: pos.debris_crystal,
        alliance_tag: pos.alliance_tag,
        is_inactive: pos.is_inactive,
        is_vacation: pos.is_vacation,
        is_banned: pos.is_banned,
        icon_url: visual.as_ref().map(|metadata| metadata.icon_url.clone()),
        visual_seed: visual.as_ref().map(|metadata| metadata.visual_seed),
        visual_version: visual.map(|metadata| metadata.visual_version),
    }
}

struct SlotVisualMetadata {
    icon_url: String,
    visual_seed: u64,
    visual_version: String,
}

fn galaxy_slot_visual_metadata(pos: &game_galaxy::GalaxyPosition) -> Option<SlotVisualMetadata> {
    let planet_id = pos.planet_id?;
    let seed = fixture_visual_seed(pos.galaxy, pos.system, pos.position, planet_id);
    Some(SlotVisualMetadata {
        icon_url: fixture_icon_url(seed),
        visual_seed: seed,
        visual_version: PLANET_VISUAL_VERSION.to_string(),
    })
}

fn fixture_visual_seed(galaxy: i32, system: i32, position: i32, planet_id: i64) -> u64 {
    if galaxy == 1 && system == 120 && position == 8 {
        return NEW_TERRA_VISUAL_SEED;
    }

    let planet_component = if planet_id < 0 {
        planet_id.wrapping_neg() as u64
    } else {
        planet_id as u64
    };

    0x5EED_0000_0000
        | ((galaxy as u64 & 0xff) << 32)
        | ((system as u64 & 0xffff) << 16)
        | ((position as u64 & 0xff) << 8)
        | (planet_component & 0xff)
}

fn fixture_icon_url(seed: u64) -> String {
    if seed == NEW_TERRA_VISUAL_SEED {
        "/assets/planet-rust-prototype/new-terra-rust-480p-icon.png".to_string()
    } else {
        format!("/assets/planet-cache/fixtures/{seed}/planet-icon.png")
    }
}
