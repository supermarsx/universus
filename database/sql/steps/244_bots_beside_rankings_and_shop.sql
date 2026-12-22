-- Migration 244: bots are not ranked and buy nothing (BOT-004, BOT-008)
--
-- Both parts depend on tables and views of other steps, so each runs only where
-- that step did.

-- The ranking reads its accounts from one view. Whatever it leaves out already,
-- it leaves out bots too.
DO $$
DECLARE
    definition TEXT;
    key_column TEXT;
BEGIN
    IF to_regclass('public.ranked_accounts') IS NULL THEN
        RETURN;
    END IF;
    definition := rtrim(pg_get_viewdef('public.ranked_accounts'::REGCLASS, TRUE), E'; \n');
    IF definition LIKE '%is_bot%' THEN
        RETURN;
    END IF;
    SELECT attname INTO key_column FROM pg_attribute
    WHERE attrelid = 'public.ranked_accounts'::REGCLASS AND attnum > 0 AND NOT attisdropped
      AND attname IN ('user_id', 'id')
    ORDER BY attname = 'user_id' DESC LIMIT 1;
    IF key_column IS NULL THEN
        RAISE EXCEPTION 'ranked_accounts has no column with the account';
    END IF;
    EXECUTE format(
        'CREATE OR REPLACE VIEW ranked_accounts AS
         SELECT accounts.* FROM (%s) AS accounts
         WHERE NOT EXISTS (
             SELECT 1 FROM users WHERE users.id = accounts.%I AND users.is_bot
         )', definition, key_column);
END $$;

DO $$
DECLARE
    guarded RECORD;
BEGIN
    FOR guarded IN
        SELECT list.name, list.actor
        FROM (VALUES
            ('payment_orders', 'user_id'),
            ('premium_purchases', 'user_id'),
            ('premium_gifts', 'sender_id')
        ) AS list (name, actor)
        JOIN information_schema.columns AS field
          ON field.table_schema = 'public' AND field.table_name = list.name
         AND field.column_name = list.actor
    LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS no_bots ON %I', guarded.name);
        EXECUTE format(
            'CREATE TRIGGER no_bots BEFORE INSERT ON %I
             FOR EACH ROW EXECUTE FUNCTION refuse_bot_account(%L)',
            guarded.name, guarded.actor);
    END LOOP;
END $$;
