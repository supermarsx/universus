-- The anti-cheat scan asks for the battles, harvests and depot supplies of a few
-- players at a time, and for the last battles at a place.
CREATE INDEX IF NOT EXISTS idx_combat_reports_defender_time
    ON combat_reports (defender_id, fought_at);
CREATE INDEX IF NOT EXISTS idx_combat_reports_place_time
    ON combat_reports (universe_id, planet_galaxy, planet_system, planet_position, fought_at);
CREATE INDEX IF NOT EXISTS idx_fleets_harvests
    ON fleets (user_id, arrival_resolved_at) WHERE mission_type = 'harvest';
CREATE INDEX IF NOT EXISTS idx_alliance_depot_supplies_host
    ON alliance_depot_supplies (host_user_id, supplied_at);
