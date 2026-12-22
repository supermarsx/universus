-- Merging universes (step 128) and the shard directory (steps 133 and 134).

-- The directory says where universes are; its rows do not belong to one. They
-- follow the accounts through directory_sync_queue, also when the directory is
-- another database.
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
          'directory_universes', 'directory_accounts', 'directory_email_claims'
      )
    ORDER BY class.relname
$$;

-- The triggers of users rest while a merge moves them, so the moved accounts
-- are queued when it is complete.
CREATE FUNCTION queue_directory_sync_after_merge() RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    INSERT INTO directory_sync_queue (user_id)
    SELECT id FROM users WHERE universe_id = NEW.target_id
    ON CONFLICT (user_id) DO UPDATE
    SET version = nextval('directory_sync_version_seq'),
        attempts = 0, next_attempt_at = now(), last_error = NULL;
    RETURN NULL;
END
$$;

CREATE TRIGGER trg_universe_merges_directory_sync
AFTER UPDATE OF completed_at ON universe_merges
FOR EACH ROW
WHEN (OLD.completed_at IS NULL AND NEW.completed_at IS NOT NULL)
EXECUTE FUNCTION queue_directory_sync_after_merge();
