-- Migration 221: find what refers to a planet
--
-- Deleting a planet looks for its rows in each of these tables. Without an
-- index each search reads the whole table while the player's rows are locked.

CREATE INDEX IF NOT EXISTS idx_fleets_origin_planet
    ON fleets (origin_planet_id) WHERE origin_planet_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_fleets_target_planet
    ON fleets (target_planet_id) WHERE target_planet_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_combat_reports_target_planet
    ON combat_reports (target_planet_id) WHERE target_planet_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_shipyard_queue_planet
    ON shipyard_queue (planet_id) WHERE planet_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_research_queue_planet
    ON research_queue (planet_id);
CREATE INDEX IF NOT EXISTS idx_player_activity_log_planet
    ON player_activity_log (planet_id) WHERE planet_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_market_listings_seller_planet
    ON market_listings (planet_id) WHERE planet_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_market_listings_any_buyer_planet
    ON market_listings (buyer_planet_id) WHERE buyer_planet_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_alliance_treasury_entries_planet
    ON alliance_treasury_entries (planet_id) WHERE planet_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_alliance_treasury_deliveries_planet
    ON alliance_treasury_deliveries (planet_id) WHERE planet_id IS NOT NULL;
