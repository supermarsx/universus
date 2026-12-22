-- Migration 161: achievements from stored events (ACH-001 to ACH-014)
--
--   player_events        what a player did, once per source. Triggers write it in
--                      the transaction of the fact, whichever program made it.
--   player_statistics  the sums, kept by the achievement job of the scheduler
--   user_achievements  what was earned, with the points of that moment
--
-- Writing an event only inserts a row, without a foreign key, so it neither
-- waits for nor blocks anything that the game does.

-- ---------------------------------------------------------------------------
-- Events and statistics
-- ---------------------------------------------------------------------------

-- `source` names the fact, such as 'fleet:17'. The same fact counts once.
-- A statistic whose name starts with 'highest_' keeps the largest amount, any
-- other one the sum.
CREATE TABLE IF NOT EXISTS player_events (
    id BIGINT GENERATED ALWAYS AS IDENTITY,
    user_id INTEGER NOT NULL,
    stat TEXT NOT NULL CHECK (stat ~ '^[a-z][a-z_]{1,39}$'),
    source TEXT NOT NULL CHECK (char_length(source) BETWEEN 1 AND 100),
    amount BIGINT NOT NULL CHECK (amount > 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    processed_at TIMESTAMPTZ,
    PRIMARY KEY (user_id, stat, source)
);
CREATE INDEX IF NOT EXISTS idx_player_events_open ON player_events (user_id, id) WHERE processed_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_player_events_done ON player_events (processed_at) WHERE processed_at IS NOT NULL;

CREATE TABLE IF NOT EXISTS player_statistics (
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    stat TEXT NOT NULL,
    value BIGINT NOT NULL CHECK (value >= 0),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, stat)
);
CREATE INDEX IF NOT EXISTS idx_player_statistics_value ON player_statistics (stat, value);

CREATE OR REPLACE FUNCTION note_game_event(
    p_user INTEGER, p_stat TEXT, p_source TEXT, p_amount BIGINT DEFAULT 1
) RETURNS VOID LANGUAGE sql AS $$
    INSERT INTO player_events (user_id, stat, source, amount)
    SELECT p_user, p_stat, p_source, p_amount
    WHERE p_user IS NOT NULL AND p_amount > 0
    ON CONFLICT (user_id, stat, source) DO NOTHING
$$;

-- Fleets that a player sends. The game itself launches those of a trade or of
-- the alliance treasury.
CREATE OR REPLACE FUNCTION note_fleet_sent() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    PERFORM note_game_event(NEW.user_id, 'fleets_sent', 'fleet:' || NEW.id);
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS game_event_fleet_sent ON fleets;
CREATE TRIGGER game_event_fleet_sent AFTER INSERT ON fleets FOR EACH ROW
    WHEN (NEW.status <> 'legacy_unclassified' AND NEW.mission_type NOT IN ('trade', 'treasury'))
    EXECUTE FUNCTION note_fleet_sent();

-- An expedition is complete when its fleet is home again without a recall.
CREATE OR REPLACE FUNCTION note_expedition() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    PERFORM note_game_event(NEW.user_id, 'expeditions_completed', 'fleet:' || NEW.id);
    IF NEW.hold_seconds >= 172800 THEN
        PERFORM note_game_event(NEW.user_id, 'long_expeditions', 'fleet:' || NEW.id);
    END IF;
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS game_event_expedition ON fleets;
CREATE TRIGGER game_event_expedition AFTER UPDATE OF status ON fleets FOR EACH ROW
    WHEN (NEW.status = 'completed' AND OLD.status IS DISTINCT FROM NEW.status
          AND NEW.mission_type = 'expedition' AND NEW.recalled_at IS NULL)
    EXECUTE FUNCTION note_expedition();

CREATE OR REPLACE FUNCTION note_battle() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.winner = 'attacker' THEN
        PERFORM note_game_event(NEW.attacker_id, 'battles_won', 'battle:' || NEW.id);
    ELSE
        PERFORM note_game_event(NEW.defender_id, 'battles_won', 'battle:' || NEW.id);
        PERFORM note_game_event(NEW.defender_id, 'defences_won', 'battle:' || NEW.id);
    END IF;
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS game_event_battle ON combat_reports;
CREATE TRIGGER game_event_battle AFTER INSERT ON combat_reports FOR EACH ROW
    WHEN (NEW.winner IN ('attacker', 'defender') AND NEW.attacker_id IS DISTINCT FROM NEW.defender_id)
    EXECUTE FUNCTION note_battle();

-- Probes that were caught bring no report.
CREATE OR REPLACE FUNCTION note_espionage() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    PERFORM note_game_event(NEW.spy_id, 'espionage_successes', 'espionage:' || NEW.id);
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS game_event_espionage ON espionage_reports;
CREATE TRIGGER game_event_espionage AFTER INSERT ON espionage_reports FOR EACH ROW
    EXECUTE FUNCTION note_espionage();

-- The first planet is the home planet.
CREATE OR REPLACE FUNCTION note_colony() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM planets WHERE user_id = NEW.user_id AND id < NEW.id) THEN
        PERFORM note_game_event(NEW.user_id, 'colonies_founded', 'planet:' || NEW.id);
    END IF;
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS game_event_colony ON planets;
CREATE TRIGGER game_event_colony AFTER INSERT ON planets FOR EACH ROW
    EXECUTE FUNCTION note_colony();

CREATE OR REPLACE FUNCTION note_moon() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    PERFORM note_game_event(NEW.user_id, 'moons_gained', 'moon:' || NEW.id);
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS game_event_moon ON moons;
CREATE TRIGGER game_event_moon AFTER INSERT ON moons FOR EACH ROW EXECUTE FUNCTION note_moon();

-- Finished orders. Levels that staff set are inserted as completed, so they do
-- not pass here.
CREATE OR REPLACE FUNCTION note_building() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    PERFORM note_game_event(
        COALESCE((SELECT user_id FROM moons WHERE id = NEW.moon_id),
                 (SELECT user_id FROM planets WHERE id = NEW.planet_id)),
        'highest_building_level', 'building:' || NEW.id, NEW.level);
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS game_event_building ON construction_queue;
CREATE TRIGGER game_event_building AFTER UPDATE OF status ON construction_queue FOR EACH ROW
    WHEN (NEW.status = 'completed' AND OLD.status IS DISTINCT FROM NEW.status)
    EXECUTE FUNCTION note_building();

CREATE OR REPLACE FUNCTION note_research() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    PERFORM note_game_event(NEW.user_id, 'highest_research_level', 'research:' || NEW.id, NEW.level);
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS game_event_research ON research_queue;
CREATE TRIGGER game_event_research AFTER UPDATE OF status ON research_queue FOR EACH ROW
    WHEN (NEW.status = 'completed' AND OLD.status IS DISTINCT FROM NEW.status)
    EXECUTE FUNCTION note_research();

-- Units are delivered one by one; `source` holds how many there are by then.
CREATE OR REPLACE FUNCTION note_units() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    PERFORM note_game_event(
        COALESCE((SELECT user_id FROM moons WHERE id = NEW.moon_id),
                 (SELECT user_id FROM planets WHERE id = NEW.planet_id)),
        'units_built', 'units:' || NEW.id || ':' || NEW.delivered_quantity,
        NEW.delivered_quantity - OLD.delivered_quantity);
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS game_event_units ON shipyard_queue;
CREATE TRIGGER game_event_units AFTER UPDATE OF delivered_quantity ON shipyard_queue FOR EACH ROW
    WHEN (NEW.delivered_quantity > OLD.delivered_quantity)
    EXECUTE FUNCTION note_units();

CREATE OR REPLACE FUNCTION note_trade() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    PERFORM note_game_event(NEW.seller_id, 'trades_completed', 'trade:' || NEW.id);
    PERFORM note_game_event(NEW.buyer_id, 'trades_completed', 'trade:' || NEW.id);
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS game_event_trade ON market_listings;
CREATE TRIGGER game_event_trade AFTER UPDATE OF status ON market_listings FOR EACH ROW
    WHEN (NEW.status = 'completed' AND OLD.status IS DISTINCT FROM NEW.status)
    EXECUTE FUNCTION note_trade();

CREATE OR REPLACE FUNCTION note_alliance_joined() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    PERFORM note_game_event(NEW.user_id, 'alliances_joined', 'alliance:' || NEW.alliance_id);
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS game_event_alliance_joined ON alliance_members;
CREATE TRIGGER game_event_alliance_joined AFTER INSERT ON alliance_members FOR EACH ROW
    EXECUTE FUNCTION note_alliance_joined();

-- The end of a war stores who took part, after it stored who won.
CREATE OR REPLACE FUNCTION note_war_won() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM alliance_wars WHERE id = NEW.war_id AND status = 'ended'
               AND winner_alliance_id = NEW.alliance_id) THEN
        PERFORM note_game_event(NEW.user_id, 'alliance_wars_won', 'war:' || NEW.war_id);
    END IF;
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS game_event_war_won ON war_participants;
CREATE TRIGGER game_event_war_won AFTER INSERT ON war_participants FOR EACH ROW
    EXECUTE FUNCTION note_war_won();

-- Production. A planet's stock is brought up to date when it is read. Only that
-- statement sets the production remainders, and what it adds is what was
-- produced (deuterium: after the fuel of the reactor). The planet collects it,
-- and an event follows at most every ten minutes.
ALTER TABLE planets
    ADD COLUMN IF NOT EXISTS metal_uncounted BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS crystal_uncounted BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS deuterium_uncounted BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS production_counted_at TIMESTAMPTZ NOT NULL DEFAULT '-infinity';
COMMENT ON COLUMN planets.metal_uncounted IS
    'Produced since production_counted_at and not yet in player_events';

CREATE OR REPLACE FUNCTION note_production(p_planet planets) RETURNS VOID LANGUAGE sql AS $$
    INSERT INTO player_events (user_id, stat, source, amount)
    SELECT p_planet.user_id, made.stat,
           'planet:' || p_planet.id || ':' || EXTRACT(EPOCH FROM clock_timestamp()), made.amount
    FROM (VALUES ('metal_produced', p_planet.metal_uncounted),
                 ('crystal_produced', p_planet.crystal_uncounted),
                 ('deuterium_produced', p_planet.deuterium_uncounted)) AS made (stat, amount)
    WHERE made.amount > 0
    ON CONFLICT (user_id, stat, source) DO UPDATE SET amount = player_events.amount + EXCLUDED.amount
$$;

CREATE OR REPLACE FUNCTION collect_production() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    NEW.metal_uncounted := OLD.metal_uncounted
        + GREATEST(COALESCE(NEW.metal, 0) - COALESCE(OLD.metal, 0), 0);
    NEW.crystal_uncounted := OLD.crystal_uncounted
        + GREATEST(COALESCE(NEW.crystal, 0) - COALESCE(OLD.crystal, 0), 0);
    NEW.deuterium_uncounted := OLD.deuterium_uncounted
        + GREATEST(COALESCE(NEW.deuterium, 0) - COALESCE(OLD.deuterium, 0), 0);
    IF NEW.metal_uncounted + NEW.crystal_uncounted + NEW.deuterium_uncounted > 0
       AND OLD.production_counted_at < clock_timestamp() - INTERVAL '10 minutes' THEN
        PERFORM note_production(NEW);
        NEW.metal_uncounted := 0;
        NEW.crystal_uncounted := 0;
        NEW.deuterium_uncounted := 0;
        NEW.production_counted_at := clock_timestamp();
    END IF;
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS planets_collect_production ON planets;
CREATE TRIGGER planets_collect_production BEFORE UPDATE OF metal_production_remainder ON planets FOR EACH ROW
    WHEN (NEW.metal IS DISTINCT FROM OLD.metal OR NEW.crystal IS DISTINCT FROM OLD.crystal
          OR NEW.deuterium IS DISTINCT FROM OLD.deuterium)
    EXECUTE FUNCTION collect_production();

-- A colony that is given up.
CREATE OR REPLACE FUNCTION count_last_production() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    PERFORM note_production(OLD);
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS planets_count_last_production ON planets;
CREATE TRIGGER planets_count_last_production AFTER DELETE ON planets FOR EACH ROW
    WHEN (OLD.metal_uncounted + OLD.crystal_uncounted + OLD.deuterium_uncounted > 0)
    EXECUTE FUNCTION count_last_production();

-- ---------------------------------------------------------------------------
-- Catalogue
-- ---------------------------------------------------------------------------

ALTER TABLE achievements
    ADD COLUMN IF NOT EXISTS category TEXT,
    ADD COLUMN IF NOT EXISTS tier TEXT,
    ADD COLUMN IF NOT EXISTS stat TEXT,
    ADD COLUMN IF NOT EXISTS threshold BIGINT,
    ADD COLUMN IF NOT EXISTS is_active BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN IF NOT EXISTS sort_order INTEGER NOT NULL DEFAULT 0;
UPDATE achievements SET points = 0 WHERE points IS NULL;
UPDATE achievements SET is_secret = FALSE WHERE is_secret IS NULL;
ALTER TABLE achievements
    ALTER COLUMN points SET NOT NULL,
    ALTER COLUMN is_secret SET NOT NULL;
ALTER TABLE achievements DROP CONSTRAINT IF EXISTS achievements_rule_valid;
ALTER TABLE achievements ADD CONSTRAINT achievements_rule_valid CHECK (
    points >= 0
    AND (category IS NULL OR category IN ('combat', 'economy', 'exploration', 'social', 'special'))
    AND (tier IS NULL OR tier IN ('bronze', 'silver', 'gold', 'platinum'))
    AND (stat IS NULL) = (threshold IS NULL)
    AND (threshold IS NULL OR threshold > 0)
);

-- 'dark_matter': value is the amount. 'booster': value is the percentage by
-- which `effect` (see gameplay_modifiers) rises for duration_hours.
ALTER TABLE rewards
    ADD COLUMN IF NOT EXISTS effect TEXT,
    ADD COLUMN IF NOT EXISTS duration_hours INTEGER;
ALTER TABLE rewards DROP CONSTRAINT IF EXISTS rewards_booster_valid;
ALTER TABLE rewards ADD CONSTRAINT rewards_booster_valid CHECK (
    reward_type <> 'booster'
    OR (value IS NOT NULL AND value BETWEEN 1 AND 100 AND duration_hours IS NOT NULL
        AND duration_hours BETWEEN 1 AND 720 AND effect IS NOT NULL
        AND effect IN ('metal', 'crystal', 'deuterium', 'energy',
                       'building_time', 'research_time', 'unit_time'))
);

ALTER TABLE user_achievements ALTER COLUMN progress TYPE BIGINT;
ALTER TABLE user_achievements
    ADD COLUMN IF NOT EXISTS points INTEGER NOT NULL DEFAULT 0,
    -- 'events', or who granted it by hand.
    ADD COLUMN IF NOT EXISTS granted_by TEXT NOT NULL DEFAULT 'events';
ALTER TABLE user_rewards ADD COLUMN IF NOT EXISTS amount INTEGER;
-- The places on the profile (ACH-007).
ALTER TABLE user_badges ADD COLUMN IF NOT EXISTS display_slot SMALLINT;
ALTER TABLE user_badges DROP CONSTRAINT IF EXISTS user_badges_display_slot_valid;
ALTER TABLE user_badges ADD CONSTRAINT user_badges_display_slot_valid
    CHECK (display_slot BETWEEN 1 AND 3);
CREATE UNIQUE INDEX IF NOT EXISTS idx_user_badges_display
    ON user_badges (user_id, display_slot) WHERE display_slot IS NOT NULL;

INSERT INTO badges (code, name, description) VALUES
    ('cadet', 'Cadet', 'Sent a first fleet'),
    ('admiral', 'Admiral', 'Sent 1,000 fleets'),
    ('industrialist', 'Industrialist', 'Produced one million metal'),
    ('magnate', 'Magnate', 'Produced 100 million metal'),
    ('architect', 'Architect', 'Raised a building to level 15'),
    ('scholar', 'Scholar', 'Reached level 10 in a technology'),
    ('merchant', 'Merchant', 'Completed 50 trades'),
    ('pioneer', 'Pioneer', 'Founded eight colonies'),
    ('moonwalker', 'Moonwalker', 'Gained a moon'),
    ('voyager', 'Voyager', 'Came back from the longest expedition'),
    ('spymaster', 'Spymaster', 'Obtained 100 espionage reports'),
    ('warlord', 'Warlord', 'Won 100 battles'),
    ('guardian', 'Guardian', 'Won ten battles as the defender'),
    ('conqueror', 'Conqueror', 'Won 1,000 battles'),
    ('diplomat', 'War Council', 'Won ten alliance wars'),
    ('laureate', 'Laureate', 'Finished a season among the first three')
ON CONFLICT (code) DO NOTHING;

-- code, name, description, category, tier, points, stat, threshold, secret,
-- Dark Matter, badge
CREATE TEMPORARY TABLE catalogue_entry ON COMMIT DROP AS
SELECT row_number() OVER () * 10 AS place, entry.* FROM (VALUES
    ('first_fleet', 'First Fleet', 'Send a fleet.',
     'exploration', 'bronze', 10, 'fleets_sent', 1::BIGINT, FALSE, 500, 'cadet'),
    ('fleet_commander', 'Fleet Commander', 'Send 100 fleets.',
     'exploration', 'silver', 25, 'fleets_sent', 100, FALSE, 300, NULL),
    ('fleet_admiral', 'Fleet Admiral', 'Send 1,000 fleets.',
     'exploration', 'gold', 50, 'fleets_sent', 1000, FALSE, 1000, 'admiral'),
    ('first_colony', 'New Horizons', 'Found a colony.',
     'exploration', 'bronze', 10, 'colonies_founded', 1, FALSE, 100, NULL),
    ('star_empire', 'Star Empire', 'Found eight colonies.',
     'exploration', 'gold', 50, 'colonies_founded', 8, FALSE, 1000, 'pioneer'),
    ('moonrise', 'Moonrise', 'Gain a moon.',
     'exploration', 'silver', 25, 'moons_gained', 1, FALSE, 300, 'moonwalker'),
    ('pathfinder', 'Pathfinder', 'Complete an expedition.',
     'exploration', 'bronze', 10, 'expeditions_completed', 1, FALSE, 100, NULL),
    ('deep_space_veteran', 'Deep Space Veteran', 'Complete 50 expeditions.',
     'exploration', 'silver', 25, 'expeditions_completed', 50, FALSE, 300, NULL),
    ('secret_expedition', 'The Long Silence', 'Complete an expedition that holds for 48 hours.',
     'exploration', 'platinum', 100, 'long_expeditions', 1, TRUE, 2500, 'voyager'),
    ('eyes_in_the_dark', 'Eyes in the Dark', 'Obtain an espionage report.',
     'exploration', 'bronze', 10, 'espionage_successes', 1, FALSE, 100, NULL),
    ('spymaster', 'Spymaster', 'Obtain 100 espionage reports.',
     'exploration', 'silver', 25, 'espionage_successes', 100, FALSE, 300, 'spymaster'),
    ('million_metal', 'Industrialist', 'Produce one million metal.',
     'economy', 'silver', 25, 'metal_produced', 1000000, FALSE, NULL, 'industrialist'),
    ('crystal_cutter', 'Crystal Cutter', 'Produce one million crystal.',
     'economy', 'silver', 25, 'crystal_produced', 1000000, FALSE, 300, NULL),
    ('deuterium_refiner', 'Deuterium Refiner', 'Produce 500,000 deuterium.',
     'economy', 'silver', 25, 'deuterium_produced', 500000, FALSE, 300, NULL),
    ('metal_empire', 'Metal Empire', 'Produce 100 million metal.',
     'economy', 'gold', 50, 'metal_produced', 100000000, FALSE, 1000, 'magnate'),
    ('foundations', 'Foundations', 'Raise a building to level 5.',
     'economy', 'bronze', 10, 'highest_building_level', 5, FALSE, 100, NULL),
    ('architect', 'Architect', 'Raise a building to level 15.',
     'economy', 'silver', 25, 'highest_building_level', 15, FALSE, 300, 'architect'),
    ('megastructure', 'Megastructure', 'Raise a building to level 30.',
     'economy', 'gold', 50, 'highest_building_level', 30, FALSE, 1000, NULL),
    ('apprentice', 'Apprentice', 'Reach level 3 in a technology.',
     'economy', 'bronze', 10, 'highest_research_level', 3, FALSE, 100, NULL),
    ('scholar', 'Scholar', 'Reach level 10 in a technology.',
     'economy', 'silver', 25, 'highest_research_level', 10, FALSE, 300, 'scholar'),
    ('shipwright', 'Shipwright', 'Build 100 ships or defences.',
     'economy', 'bronze', 10, 'units_built', 100, FALSE, 100, NULL),
    ('arsenal', 'Arsenal', 'Build 10,000 ships or defences.',
     'economy', 'gold', 50, 'units_built', 10000, FALSE, 1000, NULL),
    ('first_trade', 'First Deal', 'Complete a trade.',
     'economy', 'bronze', 10, 'trades_completed', 1, FALSE, 100, NULL),
    ('merchant', 'Merchant', 'Complete 50 trades.',
     'economy', 'silver', 25, 'trades_completed', 50, FALSE, 300, 'merchant'),
    ('first_victory', 'First Victory', 'Win a battle.',
     'combat', 'bronze', 10, 'battles_won', 1, FALSE, 100, NULL),
    ('iron_wall', 'Iron Wall', 'Win ten battles as the defender.',
     'combat', 'silver', 25, 'defences_won', 10, FALSE, 300, 'guardian'),
    ('battle_hardened', 'Battle Hardened', 'Win 100 battles.',
     'combat', 'gold', 50, 'battles_won', 100, FALSE, NULL, 'warlord'),
    ('conqueror', 'Conqueror', 'Win 1,000 battles.',
     'combat', 'platinum', 100, 'battles_won', 1000, FALSE, 2500, 'conqueror'),
    ('alliance_member', 'Stronger Together', 'Join or found an alliance.',
     'social', 'bronze', 10, 'alliances_joined', 1, FALSE, 100, NULL),
    ('first_war_won', 'Common Cause', 'Win an alliance war.',
     'social', 'bronze', 15, 'alliance_wars_won', 1, FALSE, 100, NULL),
    ('alliance_diplomat', 'War Council', 'Win ten alliance wars.',
     'social', 'silver', 30, 'alliance_wars_won', 10, FALSE, 300, 'diplomat'),
    ('season_podium', 'On the Podium', 'Finish a season among the first three.',
     'special', 'gold', 50, 'season_podiums', 1, FALSE, NULL, 'laureate')
) AS entry (code, name, description, category, tier, points, stat, threshold, secret,
            dark_matter, badge);

-- Each entry has a reward of its own, so that staff can change one alone and
-- user_rewards can hold each payment once.
INSERT INTO rewards (code, name, description, reward_type, value)
SELECT code, dark_matter || ' Dark Matter', 'For ' || name, 'dark_matter', dark_matter
FROM catalogue_entry WHERE dark_matter IS NOT NULL ORDER BY place
ON CONFLICT (code) DO NOTHING;
INSERT INTO rewards (code, name, description, reward_type, value, effect, duration_hours) VALUES
    ('battle_hardened', 'War Economy', 'Metal production +20% for seven days', 'booster', 20,
     'metal', 168)
ON CONFLICT (code) DO NOTHING;

INSERT INTO achievements (code, name, description, points, badge_id, reward_id, is_secret,
                          category, tier, stat, threshold, sort_order)
SELECT entry.code, entry.name, entry.description, entry.points, badges.id, rewards.id,
       entry.secret, entry.category, entry.tier, entry.stat, entry.threshold, entry.place
FROM catalogue_entry AS entry
LEFT JOIN badges ON badges.code = entry.badge
LEFT JOIN rewards ON rewards.code = entry.code
ORDER BY entry.place
ON CONFLICT (code) DO UPDATE SET
    name = EXCLUDED.name, description = EXCLUDED.description, points = EXCLUDED.points,
    badge_id = EXCLUDED.badge_id, reward_id = EXCLUDED.reward_id, is_secret = EXCLUDED.is_secret,
    category = EXCLUDED.category, tier = EXCLUDED.tier, stat = EXCLUDED.stat,
    threshold = EXCLUDED.threshold, sort_order = EXCLUDED.sort_order;

INSERT INTO notification_types (type_name, category, description, default_priority, icon) VALUES
    ('achievement_unlocked', 'system', 'Achievement unlocked', 2, 'trophy')
ON CONFLICT (type_name) DO NOTHING;
