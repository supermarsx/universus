-- What a move of a universe to another shard does with the tables that came with
-- retention, the settings pages and the approvals (SHD-016). The kinds are
-- explained in step 259.

INSERT INTO universe_move_exceptions (table_name, kind)
SELECT name, 'platform'
FROM unnest(ARRAY['communication_email_settings', 'sign_in_provider_roles']) AS name
UNION ALL
SELECT name, 'shard'
FROM unnest(ARRAY[
    'retention_approvals', 'retention_run_counts', 'retention_runs', 'retention_settings',
    'staff_refusal_counts'
]) AS name
ON CONFLICT (table_name) DO NOTHING;

-- An approval stays with the person who asked, like the token that was used. Its
-- universe is only told: it says where the change took effect, and that place may
-- be on another shard after a move.
INSERT INTO universe_move_exceptions (table_name, kind, condition) VALUES
    ('mcp_approvals', 'universe',
     'user_id IN (SELECT id FROM public.users WHERE universe_id = ANY ($1))')
ON CONFLICT (table_name) DO NOTHING;
ALTER TABLE mcp_approvals DROP CONSTRAINT IF EXISTS mcp_approvals_universe_id_fkey;

-- A move runs these conditions as the owner of the tables, and a departure lets
-- it delete a universe here. Only the owner writes them; the services read.
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'universus_app') THEN
        REVOKE INSERT, UPDATE, DELETE ON universe_move_exceptions, universe_departures
            FROM universus_app;
    END IF;
END $$;
