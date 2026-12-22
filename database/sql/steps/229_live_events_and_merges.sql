-- Migration 229: a merge leaves the live events of its universes where they are
--
-- live_events has a universe_id, so a merge took its rows over as history. The
-- one row that tells the old universe about the switch then named the new one,
-- and every window of the old universe missed it. The rows live for minutes and
-- have no history to keep.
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
          'chat_channels', 'live_events'
      )
    ORDER BY class.relname
$$;
