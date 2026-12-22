-- Migration 187: computer-controlled players (BOT-001 to BOT-010)
--
-- A bot is an ordinary account that nobody can sign in to. Its name ends with
-- ' [BOT]', which no name chosen by a person can contain, so the mark is
-- wherever the name is. None of these tables has a universe_id: a bot is in the
-- universe of its account, and moves with it in a merge.

ALTER TABLE users ADD COLUMN IF NOT EXISTS is_bot BOOLEAN NOT NULL DEFAULT FALSE;
COMMENT ON COLUMN users.is_bot IS
    'Controlled by the server. Never ranked, never accused by automatic rules.';
ALTER TABLE users DROP CONSTRAINT IF EXISTS users_bot_mark;
-- NOT VALID: the names of people are not read again now.
ALTER TABLE users ADD CONSTRAINT users_bot_mark CHECK (
    privacy_erased_at IS NOT NULL OR is_bot = (RIGHT(username, 6) = ' [BOT]')
) NOT VALID;
CREATE INDEX IF NOT EXISTS idx_users_bots ON users (universe_id, id) WHERE is_bot;

CREATE SEQUENCE IF NOT EXISTS bot_number_seq;

CREATE TABLE IF NOT EXISTS bots (
    user_id INTEGER PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    personality TEXT NOT NULL CHECK (personality IN
        ('aggressive', 'defensive', 'trader', 'explorer', 'miner', 'balanced')),
    difficulty SMALLINT NOT NULL CHECK (difficulty BETWEEN 1 AND 10),
    seed BIGINT NOT NULL,
    active_from_hour SMALLINT NOT NULL CHECK (active_from_hour BETWEEN 0 AND 23),
    active_hours SMALLINT NOT NULL CHECK (active_hours BETWEEN 1 AND 24),
    actions_per_hour SMALLINT NOT NULL CHECK (actions_per_hour BETWEEN 1 AND 30),
    state TEXT NOT NULL DEFAULT 'active'
        CHECK (state IN ('active', 'paused', 'removing', 'removed')),
    next_turn_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    turns BIGINT NOT NULL DEFAULT 0 CHECK (turns >= 0),
    last_turn_at TIMESTAMPTZ,
    -- Turns in a row that ended with a fault of the server.
    failures INTEGER NOT NULL DEFAULT 0 CHECK (failures >= 0),
    last_error TEXT,
    created_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    removed_at TIMESTAMPTZ
);
COMMENT ON COLUMN bots.active_from_hour IS 'Hour of the day in UTC.';
CREATE INDEX IF NOT EXISTS idx_bots_due ON bots (next_turn_at, user_id)
    WHERE state IN ('active', 'removing');
CREATE INDEX IF NOT EXISTS idx_bots_created_by ON bots (created_by) WHERE created_by IS NOT NULL;

-- What a bot is about to do is written here first. If its worker dies, the next
-- one looks whether it was done, so nothing is done twice.
CREATE TABLE IF NOT EXISTS bot_turns (
    user_id INTEGER NOT NULL REFERENCES bots (user_id) ON DELETE CASCADE,
    turn BIGINT NOT NULL,
    kind TEXT NOT NULL,
    -- Names what is tried, so that a refused order waits before it is tried again.
    action_key TEXT NOT NULL,
    action JSONB NOT NULL,
    why TEXT NOT NULL,
    -- Newest order of that queue before this one. An order that this turn gave
    -- has a higher number.
    before_id BIGINT NOT NULL DEFAULT 0,
    state TEXT NOT NULL DEFAULT 'planned'
        CHECK (state IN ('planned', 'done', 'refused', 'lost')),
    detail TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at TIMESTAMPTZ,
    PRIMARY KEY (user_id, turn),
    CHECK ((state = 'planned') = (finished_at IS NULL))
);
CREATE INDEX IF NOT EXISTS idx_bot_turns_planned ON bot_turns (user_id) WHERE state = 'planned';
CREATE INDEX IF NOT EXISTS idx_bot_turns_created ON bot_turns (created_at);

ALTER TABLE universes ADD COLUMN IF NOT EXISTS bots_paused BOOLEAN NOT NULL DEFAULT FALSE;

-- For the limits on attacks by and on bots.
CREATE INDEX IF NOT EXISTS idx_fleets_hostile_launches
    ON fleets (target_owner_id, departed_at DESC)
    WHERE mission_type IN ('attack', 'acs_attack', 'acs_join', 'destroy', 'espionage');

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, validation_rules, is_public)
SELECT category.category_id, setting.key, setting.name, setting.description, setting.data_type,
       setting.value, setting.value, setting.min_value, setting.max_value,
       CASE WHEN setting.data_type = 'number' THEN '{"integer": true}'::jsonb END, FALSE
FROM (VALUES
    ('bots.enabled', 'Bots Play',
     'Whether computer players act at all. Off pauses every bot at its next decision',
     'boolean', 'true', NULL::NUMERIC, NULL::NUMERIC),
    ('bots.attacks_on_one_player_per_day', 'Bot Attacks per Player',
     'Attacks that all bots together may start on one player in 24 hours, and as many espionage flights; 0 means that bots leave players alone. One bot never attacks the same player twice in 24 hours',
     'number', '3', 0, 100),
    ('bots.raids_per_bot_per_day', 'Attacks on One Bot',
     'Attacks one player may start on the same bot in 24 hours; 0 is no limit',
     'number', '3', 0, 1000),
    ('bots.raids_by_player_per_day', 'Attacks on Bots per Player',
     'Attacks one player may start on all bots together in 24 hours; 0 is no limit',
     'number', '20', 0, 10000)
) AS setting (key, name, description, data_type, value, min_value, max_value)
JOIN config_categories AS category ON category.category_name = 'gameplay'
ON CONFLICT (parameter_key) DO NOTHING;

DO $$
BEGIN
    IF (SELECT COUNT(*) FROM config_parameters WHERE parameter_key LIKE 'bots.%') < 4 THEN
        RAISE EXCEPTION 'settings for bots are missing: is the category gameplay there?';
    END IF;
END $$;

-- What a bot never does, whoever asks for it (BOT-008, BOT-009). The argument
-- is the column with the account that acts.
CREATE OR REPLACE FUNCTION refuse_bot_account() RETURNS TRIGGER
LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM users
        WHERE id = (to_jsonb(NEW) ->> TG_ARGV[0])::INTEGER AND is_bot
    ) THEN
        RAISE EXCEPTION 'a bot cannot have a row in %', TG_TABLE_NAME
            USING ERRCODE = 'check_violation', CONSTRAINT = 'no_bots';
    END IF;
    RETURN NEW;
END $$;

DO $$
DECLARE
    guarded RECORD;
BEGIN
    FOR guarded IN
        SELECT * FROM (VALUES
            ('auth_sessions', 'user_id'),
            ('staff_role_grants', 'user_id'),
            ('alliance_members', 'user_id'),
            ('alliance_applications', 'user_id'),
            ('messages', 'from_user_id'),
            ('chat_messages', 'user_id'),
            ('communication_verified_contacts', 'user_id')
        ) AS list (name, actor)
    LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS no_bots ON %I', guarded.name);
        EXECUTE format(
            'CREATE TRIGGER no_bots BEFORE INSERT ON %I
             FOR EACH ROW EXECUTE FUNCTION refuse_bot_account(%L)',
            guarded.name, guarded.actor);
    END LOOP;
END $$;

-- Notices for a bot stay in the game. Nothing is sent to its address, and the
-- event that caused the notice goes on.
CREATE OR REPLACE FUNCTION drop_mail_to_bot() RETURNS TRIGGER
LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM users WHERE id = NEW.user_id AND is_bot) THEN
        RETURN NULL;
    END IF;
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS no_mail_to_bots ON communication_outbox;
CREATE TRIGGER no_mail_to_bots BEFORE INSERT ON communication_outbox
    FOR EACH ROW EXECUTE FUNCTION drop_mail_to_bot();

-- Everything that passed between a person and a bot, for anti-cheat. The sides
-- of a trade are two rows. Loot of a joint attack is listed for its leader.
CREATE OR REPLACE VIEW bot_resource_flows AS
WITH flow AS (
    SELECT defender_id AS giver, attacker_id AS receiver, 'loot' AS kind,
           COALESCE(loot_metal, 0) AS metal, COALESCE(loot_crystal, 0) AS crystal,
           COALESCE(loot_deuterium, 0) AS deuterium,
           fought_at AS happened_at, 'combat_reports' AS source, id::BIGINT AS source_id
    FROM combat_reports
    WHERE COALESCE(loot_metal, 0) + COALESCE(loot_crystal, 0) + COALESCE(loot_deuterium, 0) > 0
    UNION ALL
    SELECT seller_id, buyer_id, 'trade',
           CASE offered_resource WHEN 'metal' THEN offered_amount ELSE 0 END,
           CASE offered_resource WHEN 'crystal' THEN offered_amount ELSE 0 END,
           CASE offered_resource WHEN 'deuterium' THEN offered_amount ELSE 0 END,
           accepted_at, 'market_listings', id
    FROM market_listings WHERE accepted_at IS NOT NULL
    UNION ALL
    SELECT buyer_id, seller_id, 'trade',
           CASE wanted_resource WHEN 'metal' THEN wanted_amount ELSE 0 END,
           CASE wanted_resource WHEN 'crystal' THEN wanted_amount ELSE 0 END,
           CASE wanted_resource WHEN 'deuterium' THEN wanted_amount ELSE 0 END,
           accepted_at, 'market_listings', id
    FROM market_listings WHERE accepted_at IS NOT NULL
    UNION ALL
    SELECT user_id, target_owner_id, 'transport',
           launched_cargo_metal, launched_cargo_crystal, launched_cargo_deuterium,
           departed_at, 'fleets', id
    FROM fleets
    WHERE mission_type = 'transport' AND recalled_at IS NULL
      AND launched_cargo_metal + launched_cargo_crystal + launched_cargo_deuterium > 0
)
SELECT CASE WHEN giver.is_bot THEN receiver.id ELSE giver.id END AS player_id,
       CASE WHEN giver.is_bot THEN giver.id ELSE receiver.id END AS bot_id,
       giver.is_bot AS to_player,
       flow.kind, flow.metal, flow.crystal, flow.deuterium, flow.happened_at,
       flow.source, flow.source_id
FROM flow
JOIN users AS giver ON giver.id = flow.giver
JOIN users AS receiver ON receiver.id = flow.receiver
WHERE giver.is_bot <> receiver.is_bot;
COMMENT ON VIEW bot_resource_flows IS
    'Resources between people and bots: loot, trades and transports.';
