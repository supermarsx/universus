-- Migration 126: production and time modifiers, and ships a space dock saves
--
-- A modifier belongs to one player or to a whole universe. Percentages of the
-- same effect add up. To end one early, set `ends_at`; deleting a row takes
-- away what it gave to planets that were not read since.
--
-- metal, crystal, deuterium, energy   raise output of mines and power plants
-- building_time, research_time, unit_time   raise working speed: +100 halves the time

CREATE TABLE IF NOT EXISTS gameplay_modifiers (
    id BIGSERIAL PRIMARY KEY,
    user_id INTEGER REFERENCES users(id) ON DELETE CASCADE,
    universe_id BIGINT REFERENCES universes(id) ON DELETE CASCADE,
    effect VARCHAR(20) NOT NULL,
    bonus_percent DOUBLE PRECISION NOT NULL,
    source VARCHAR(100) NOT NULL,
    starts_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    ends_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT gameplay_modifiers_scope_valid CHECK (num_nonnulls(user_id, universe_id) = 1),
    CONSTRAINT gameplay_modifiers_effect_valid CHECK (effect IN (
        'metal', 'crystal', 'deuterium', 'energy', 'building_time', 'research_time', 'unit_time'
    )),
    CONSTRAINT gameplay_modifiers_bonus_valid CHECK (bonus_percent BETWEEN -90 AND 1000),
    CONSTRAINT gameplay_modifiers_time_valid CHECK (
        isfinite(starts_at) AND (ends_at IS NULL OR (isfinite(ends_at) AND ends_at >= starts_at))
    )
);
CREATE INDEX IF NOT EXISTS idx_gameplay_modifiers_user
    ON gameplay_modifiers (user_id, ends_at) WHERE user_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_gameplay_modifiers_universe
    ON gameplay_modifiers (universe_id, ends_at) WHERE universe_id IS NOT NULL;

-- `ships` maps unit keys to counts.
CREATE TABLE IF NOT EXISTS space_dock_wrecks (
    id BIGSERIAL PRIMARY KEY,
    planet_id INTEGER NOT NULL REFERENCES planets(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    ships JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    claimed_at TIMESTAMPTZ,
    CONSTRAINT space_dock_wrecks_ships_valid CHECK (jsonb_typeof(ships) = 'object')
);
CREATE INDEX IF NOT EXISTS idx_space_dock_wrecks_open
    ON space_dock_wrecks (planet_id, expires_at) WHERE claimed_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_space_dock_wrecks_user ON space_dock_wrecks (user_id);
