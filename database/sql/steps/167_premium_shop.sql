-- What Dark Matter buys: boosters, officers and resource packs.

-- `effects` for boosters and officers: percentages by key. The keys of
-- gameplay_modifiers.effect act on production and working time; the others
-- are read from premium_effects where they apply:
--   building_queue   more waiting building orders per planet
--   fleet_slots      more fleets in flight
--   fleet_speed      percent
--   ship_losses      percent fewer ships lost in combat
--   defence          percent more structure, shield and weapons of defences
--   protection       percent: 50 divides what an attacker can load by 1.5
-- For resource packs: metal, crystal, deuterium.
CREATE TABLE IF NOT EXISTS premium_items (
    code VARCHAR(60) PRIMARY KEY CHECK (code ~ '^[a-z][a-z0-9-]*$'),
    category TEXT NOT NULL CHECK (category IN ('booster', 'officer', 'resource_pack')),
    -- Only the strongest effect of a group counts at a time (PRM-005).
    effect_group VARCHAR(40),
    price INTEGER NOT NULL CHECK (price > 0),
    duration_hours INTEGER CHECK (duration_hours BETWEEN 1 AND 8760),
    effects JSONB NOT NULL CHECK (jsonb_typeof(effects) = 'object'),
    position INTEGER NOT NULL DEFAULT 0,
    active BOOLEAN NOT NULL DEFAULT TRUE,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK ((category = 'resource_pack') = (duration_hours IS NULL)),
    CHECK ((category = 'resource_pack') = (effect_group IS NULL))
);

-- Not active yet: those whose effect the fleet code does not read. Selling
-- them would take Dark Matter for nothing (PRM-006).
INSERT INTO premium_items
    (code, category, effect_group, price, duration_hours, effects, position, active)
VALUES
    ('booster-production-bronze', 'booster', 'production', 500, 24,
     '{"metal": 10, "crystal": 10, "deuterium": 10}', 10, TRUE),
    ('booster-production-silver', 'booster', 'production', 1200, 72,
     '{"metal": 20, "crystal": 20, "deuterium": 20}', 11, TRUE),
    ('booster-production-gold', 'booster', 'production', 3000, 168,
     '{"metal": 30, "crystal": 30, "deuterium": 30}', 12, TRUE),
    ('booster-research', 'booster', 'research', 1000, 48, '{"research_time": 25}', 20, TRUE),
    ('booster-research-elite', 'booster', 'research', 2000, 24, '{"research_time": 50}', 21, TRUE),
    ('booster-building', 'booster', 'building', 1000, 48, '{"building_time": 20}', 30, TRUE),
    ('booster-fleet-speed', 'booster', 'fleet_speed', 800, 24, '{"fleet_speed": 30}', 40, FALSE),
    ('booster-protection', 'booster', 'protection', 1500, 72, '{"protection": 50}', 50, FALSE),
    ('officer-commander', 'officer', 'commander', 5000, 168, '{"building_queue": 2}', 60, TRUE),
    ('officer-admiral', 'officer', 'admiral', 5000, 168,
     '{"fleet_slots": 2, "ship_losses": 5}', 61, FALSE),
    ('officer-engineer', 'officer', 'engineer', 5000, 168, '{"energy": 10, "defence": 10}', 62, FALSE),
    ('officer-geologist', 'officer', 'geologist', 5000, 168,
     '{"metal": 10, "crystal": 10, "deuterium": 10}', 63, TRUE),
    ('officer-technocrat', 'officer', 'technocrat', 5000, 168, '{"research_time": 25}', 64, TRUE),
    ('pack-starter', 'resource_pack', NULL, 1000, NULL,
     '{"metal": 50000, "crystal": 30000, "deuterium": 10000}', 70, TRUE),
    ('pack-advanced', 'resource_pack', NULL, 5000, NULL,
     '{"metal": 300000, "crystal": 150000, "deuterium": 75000}', 71, TRUE),
    ('pack-elite', 'resource_pack', NULL, 15000, NULL,
     '{"metal": 1000000, "crystal": 500000, "deuterium": 250000}', 72, TRUE)
ON CONFLICT DO NOTHING;

-- One row per purchase, with what the item was at that time.
CREATE TABLE IF NOT EXISTS premium_purchases (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    command_id VARCHAR(64) NOT NULL CHECK (char_length(command_id) BETWEEN 8 AND 64),
    item_code VARCHAR(60) NOT NULL,
    -- For resource packs.
    planet_id INTEGER REFERENCES planets (id) ON DELETE SET NULL,
    -- For gifts.
    recipient_id INTEGER REFERENCES users (id) ON DELETE SET NULL,
    item JSONB NOT NULL,
    price INTEGER NOT NULL CHECK (price > 0),
    answer JSONB NOT NULL DEFAULT '{}',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (user_id, command_id)
);
CREATE INDEX IF NOT EXISTS idx_premium_purchases_user ON premium_purchases (user_id, id DESC);

-- What was bought, for its whole time. What acts on production and working
-- time is worked out from these into gameplay_modifiers.
CREATE TABLE IF NOT EXISTS premium_effects (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    purchase_id BIGINT REFERENCES premium_purchases (id) ON DELETE SET NULL,
    item_code VARCHAR(60) NOT NULL,
    effect_group VARCHAR(40) NOT NULL,
    effects JSONB NOT NULL,
    starts_at TIMESTAMPTZ NOT NULL,
    ends_at TIMESTAMPTZ NOT NULL CHECK (ends_at > starts_at),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_premium_effects_user ON premium_effects (user_id, ends_at);
