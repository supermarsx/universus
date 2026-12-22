-- Migration 149: chat of a universe and of an alliance (CHT-001 to CHT-010)
--
-- The tables of step 06 are used further. Each universe has a global, a trade
-- and a help channel, each alliance has one of its own. The channels step 06
-- filled in belong to no universe; nobody can open them.
--
-- A new shard gives its first universe another number as long as nothing refers
-- to it. Its channels are no use of it, so they follow.

ALTER TABLE chat_channels
    ADD COLUMN IF NOT EXISTS universe_id BIGINT
        REFERENCES universes(id) ON UPDATE CASCADE ON DELETE CASCADE,
    ADD COLUMN IF NOT EXISTS alliance_id INTEGER REFERENCES alliances(id) ON DELETE CASCADE,
    ADD CONSTRAINT chat_channels_one_owner_check CHECK (
        (universe_id IS NULL OR (alliance_id IS NULL AND channel_type IN ('global', 'trade', 'help')))
        AND (alliance_id IS NULL OR channel_type = 'alliance')
    );
CREATE UNIQUE INDEX IF NOT EXISTS chat_channels_one_per_universe
    ON chat_channels (universe_id, channel_type) WHERE universe_id IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS chat_channels_one_per_alliance
    ON chat_channels (alliance_id) WHERE alliance_id IS NOT NULL;

CREATE OR REPLACE FUNCTION chat_add_universe_channels()
RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO chat_channels
        (channel_name, channel_type, universe_id, max_message_length, rate_limit_seconds)
    SELECT format('universe %s %s', NEW.id, kind.name), kind.name, NEW.id, 500, kind.seconds
    FROM (VALUES ('global', 3), ('trade', 5), ('help', 5)) AS kind (name, seconds);
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER universes_chat_channels
AFTER INSERT ON universes
FOR EACH ROW EXECUTE FUNCTION chat_add_universe_channels();

CREATE OR REPLACE FUNCTION chat_add_alliance_channel()
RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO chat_channels
        (channel_name, channel_type, alliance_id, max_message_length, rate_limit_seconds)
    VALUES (format('alliance %s', NEW.id), 'alliance', NEW.id, 1000, 2);
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER alliances_chat_channel
AFTER INSERT ON alliances
FOR EACH ROW EXECUTE FUNCTION chat_add_alliance_channel();

INSERT INTO chat_channels
    (channel_name, channel_type, universe_id, max_message_length, rate_limit_seconds)
SELECT format('universe %s %s', universe.id, kind.name), kind.name, universe.id, 500, kind.seconds
FROM universes AS universe
CROSS JOIN (VALUES ('global', 3), ('trade', 5), ('help', 5)) AS kind (name, seconds);
INSERT INTO chat_channels
    (channel_name, channel_type, alliance_id, max_message_length, rate_limit_seconds)
SELECT format('alliance %s', id), 'alliance', id, 1000, 2 FROM alliances;

-- Whether this player may read and write a channel now (CHT-004). The one rule
-- for sending, history, reports and live delivery.
CREATE OR REPLACE FUNCTION chat_channel_is_open_to(p_channel INTEGER, p_user INTEGER)
RETURNS BOOLEAN AS $$
    SELECT EXISTS (
        SELECT 1
        FROM chat_channels AS channel
        JOIN users AS player ON player.id = p_user
        LEFT JOIN alliance_members AS member ON member.user_id = player.id
        WHERE channel.id = p_channel AND channel.is_active
          AND (channel.universe_id = player.universe_id
               OR channel.alliance_id = member.alliance_id)
    );
$$ LANGUAGE sql STABLE;

ALTER TABLE chat_messages
    ADD COLUMN IF NOT EXISTS sent_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS command_id VARCHAR(64),
    ADD COLUMN IF NOT EXISTS request_fingerprint BYTEA;
UPDATE chat_messages SET sent_at = COALESCE(created_at AT TIME ZONE 'UTC', now()) WHERE sent_at IS NULL;
UPDATE chat_messages SET is_deleted = FALSE WHERE is_deleted IS NULL;
ALTER TABLE chat_messages
    ALTER COLUMN sent_at SET DEFAULT now(),
    ALTER COLUMN sent_at SET NOT NULL,
    ALTER COLUMN is_deleted SET NOT NULL,
    ADD CONSTRAINT chat_messages_sent_by_player_check CHECK (
        command_id IS NULL OR (char_length(command_id) > 0 AND request_fingerprint IS NOT NULL)
    );
CREATE UNIQUE INDEX IF NOT EXISTS chat_messages_one_per_command
    ON chat_messages (user_id, command_id) WHERE command_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_chat_messages_channel_line ON chat_messages (channel_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_chat_messages_author_line
    ON chat_messages (user_id, channel_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_chat_messages_sent_at ON chat_messages (sent_at);

-- Restrictions. The times had no zone and were written in that of the session,
-- which is also how they are read here. The staff member may be gone, or may be
-- the server itself, which has no account.
ALTER TABLE chat_restrictions
    ALTER COLUMN expires_at TYPE TIMESTAMPTZ,
    ALTER COLUMN created_at TYPE TIMESTAMPTZ,
    ALTER COLUMN restricted_by DROP NOT NULL,
    DROP CONSTRAINT IF EXISTS chat_restrictions_restricted_by_fkey,
    ADD CONSTRAINT chat_restrictions_restricted_by_fkey
        FOREIGN KEY (restricted_by) REFERENCES users(id) ON DELETE SET NULL;
CREATE INDEX IF NOT EXISTS idx_chat_restrictions_restricted_by
    ON chat_restrictions (restricted_by);

-- The unique constraint of step 06 does not see two rows without a channel. Of
-- such rows the one that lasts longest stays.
DELETE FROM chat_restrictions AS spare
USING chat_restrictions AS kept
WHERE spare.channel_id IS NULL AND kept.channel_id IS NULL
  AND spare.user_id = kept.user_id AND spare.restriction_type = kept.restriction_type
  AND (COALESCE(kept.expires_at, 'infinity'), kept.id)
    > (COALESCE(spare.expires_at, 'infinity'), spare.id);
CREATE UNIQUE INDEX IF NOT EXISTS chat_restrictions_one_per_scope
    ON chat_restrictions (user_id, COALESCE(channel_id, 0), restriction_type);

-- Erasure of an account removes what was written about it here. Its lines are
-- deleted by the erasure job.
CREATE OR REPLACE FUNCTION users_erase_chat_restrictions()
RETURNS TRIGGER AS $$
BEGIN
    DELETE FROM chat_restrictions WHERE user_id = NEW.id;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER users_erase_chat_restrictions
AFTER UPDATE OF privacy_erased_at ON users
FOR EACH ROW
WHEN (OLD.privacy_erased_at IS NULL AND NEW.privacy_erased_at IS NOT NULL)
EXECUTE FUNCTION users_erase_chat_restrictions();

-- The channels of a universe stay with it when it is merged into another, which
-- has its own. Those of an alliance follow its members.
CREATE OR REPLACE FUNCTION universe_member_tables()
RETURNS SETOF REGCLASS
LANGUAGE SQL
STABLE
AS $$
    SELECT class.oid::REGCLASS
    FROM pg_class AS class
    JOIN pg_attribute AS field ON field.attrelid = class.oid
    WHERE class.relnamespace = 'public'::REGNAMESPACE
      AND class.relkind IN ('r', 'p')
      AND NOT class.relispartition
      AND field.attname = 'universe_id'
      AND field.atttypid = 'BIGINT'::REGTYPE
      AND NOT field.attisdropped
      AND class.relname NOT IN (
          'universe_changes', 'communication_channel_policies',
          'gameplay_modifiers', 'production_rate_changes',
          'directory_universes', 'directory_accounts', 'directory_email_claims',
          'chat_channels'
      )
    ORDER BY class.relname
$$;

-- The keyword filter (CHT-005). Not public: the words would show how to get
-- around it.
INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, is_public)
SELECT category.category_id, setting.key, setting.name, setting.description, setting.data_type,
       setting.value, setting.value, FALSE
FROM (VALUES
    ('chat.blocked_words', 'Blocked Words in Chat',
     'Lists of words by language, for example {"en-US": ["word"], "pt-PT": ["palavra"]}. All lists apply to every line; case and accents do not matter',
     'json', '{}'),
    ('chat.filter_action', 'Action for Blocked Words',
     'hide: the word is replaced by asterisks. refuse: the line is not sent. report: the line is sent and moderators see it',
     'string', 'refuse')
) AS setting (key, name, description, data_type, value)
JOIN config_categories AS category ON category.category_name = 'moderation'
ON CONFLICT (parameter_key) DO NOTHING;
ALTER TABLE config_parameters
    ADD CONSTRAINT config_parameters_chat_filter_check CHECK (
        CASE parameter_key
            WHEN 'chat.filter_action' THEN current_value IN ('hide', 'refuse', 'report')
            WHEN 'chat.blocked_words' THEN
                jsonb_typeof(current_value::JSONB) = 'object'
                AND NOT jsonb_path_exists(current_value::JSONB,
                    'strict $.* ? (@.type() != "array")')
                AND NOT jsonb_path_exists(current_value::JSONB,
                    'strict $.*[*] ? (@.type() != "string")', silent => TRUE)
            ELSE TRUE
        END
    );
DO $$
BEGIN
    IF (SELECT COUNT(*) FROM config_parameters
        WHERE parameter_key IN ('chat.blocked_words', 'chat.filter_action')) <> 2 THEN
        RAISE EXCEPTION 'the setting category moderation is missing';
    END IF;
END $$;
