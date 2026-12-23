-- Which rows belong to a universe, so that it can move to another shard
-- (SHD-016, SHD-017).
--
-- Most tables need nothing here: one with a universe_id belongs to its universe,
-- and one that must refer to such a row belongs with that row. This table names
-- the others. A later step that adds a table which is neither has to add it
-- here; a test fails until it does.
--
--   universe  belongs to a universe; the condition says how ($1: universe ids)
--   platform  the same on every shard; the first shard is the original
--   shared    added to the other shard by a move, and stays here as well
--   shard     about this database alone; never leaves it
--   unused    nothing in the services writes it
CREATE TABLE IF NOT EXISTS universe_move_exceptions (
    table_name TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('universe', 'platform', 'shared', 'shard', 'unused')),
    condition TEXT,
    CHECK ((kind = 'universe') = (condition IS NOT NULL))
);

INSERT INTO universe_move_exceptions (table_name, kind, condition) VALUES
    ('universes', 'universe', 'id = ANY ($1)'),
    ('universe_merges', 'universe', 'target_id = ANY ($1) AND source_id = ANY ($1)'),
    ('gameplay_modifiers', 'universe',
     'universe_id = ANY ($1) OR user_id IN (SELECT id FROM public.users WHERE universe_id = ANY ($1))'),
    ('construction_queue', 'universe',
     'planet_id IN (SELECT id FROM public.planets WHERE universe_id = ANY ($1))
      OR moon_id IN (SELECT id FROM public.moons WHERE universe_id = ANY ($1))'),
    ('shipyard_queue', 'universe',
     'planet_id IN (SELECT id FROM public.planets WHERE universe_id = ANY ($1))
      OR moon_id IN (SELECT id FROM public.moons WHERE universe_id = ANY ($1))'),
    ('payment_events', 'universe',
     'order_id IN (SELECT id FROM public.payment_orders WHERE universe_id = ANY ($1))'),
    ('payment_differences', 'universe',
     'order_id IN (SELECT id FROM public.payment_orders WHERE universe_id = ANY ($1))'),
    -- Rights go with the person, also those for all universes.
    ('staff_role_grants', 'universe',
     'user_id IN (SELECT id FROM public.users WHERE universe_id = ANY ($1))'),
    ('admin_audit_logs', 'universe',
     'admin_id IN (SELECT id FROM public.users WHERE universe_id = ANY ($1))')
ON CONFLICT (table_name) DO NOTHING;

INSERT INTO universe_move_exceptions (table_name, kind, condition)
SELECT name, 'universe', 'user_id IN (SELECT id FROM public.users WHERE universe_id = ANY ($1))'
FROM unnest(ARRAY[
    'admin_users', 'admin_player_tags', 'analytics_events', 'player_events', 'security_audit_logs',
    'shop_discount_uses', 'user_blocks'
]) AS name
ON CONFLICT (table_name) DO NOTHING;

INSERT INTO universe_move_exceptions (table_name, kind)
SELECT name, 'platform'
FROM unnest(ARRAY[
    'achievements', 'ad_campaigns', 'ad_consent_texts', 'ad_images', 'ad_networks', 'ad_placements',
    'ad_settings', 'antiabuse_rule_versions', 'badges', 'communication_sms_settings',
    'communication_templates', 'config_categories', 'config_change_history', 'config_parameters',
    'cosmetics', 'matrix_levels', 'matrix_sources', 'mcp_policy_versions', 'notification_types',
    'payment_limits', 'payment_pack_prices', 'payment_packs', 'payment_settings', 'permissions',
    'premium_items', 'promotion_codes', 'promotion_settings', 'rewards', 'role_permissions', 'roles',
    'shop_sales', 'staff_security_settings', 'status_incidents', 'theme_assets',
    'theme_configurations', 'theme_schedules', 'themes'
]) AS name
UNION ALL
SELECT name, 'shared' FROM unnest(ARRAY['communication_blocks', 'mcp_clients']) AS name
UNION ALL
SELECT name, 'shard'
FROM unnest(ARRAY[
    'ad_counts', 'admin_notifications', 'admin_site_address', 'analytics_daily_usage',
    'antiabuse_scan_state', 'auth_identity_claims', 'auth_login_throttles', 'auth_oauth_flows',
    'auth_used_challenges', 'communication_channel_status', 'cross_server_messages',
    'directory_accounts', 'directory_email_claims', 'directory_id_blocks', 'directory_identity',
    'directory_shards', 'directory_sync_queue', 'directory_universes', 'live_event_horizons',
    'live_events', 'payment_reconciliations', 'payment_reports', 'planet_images', 'ranking_changes',
    'scheduled_tasks', 'score_check_differences', 'score_checks', 'service_leases',
    'shard_registration', 'shard_routing_meta', 'shard_servers', 'theme_activations',
    'universe_move_exceptions', 'universus_schema_migration_attempts',
    'universus_schema_migration_runs', 'universus_schema_migrations', 'worker_heartbeats'
]) AS name
UNION ALL
SELECT name, 'unused'
FROM unnest(ARRAY[
    'admin_settings', 'alliance_event_participation', 'alliance_events', 'alliance_seeds',
    'bot_generation_templates', 'combat_debris', 'combat_events_precise', 'config_cache',
    'config_locks', 'config_templates', 'debris_claims', 'debris_cleanup', 'debris_events',
    'debris_resources', 'debris_salvage', 'galaxy_seeds', 'game_events', 'game_settings',
    'generated_bots', 'legacy_debris_fields_quarantine', 'planet_resources',
    'player_component_inventory', 'player_placement_rules', 'player_placements',
    'resource_distribution_patterns', 'rip_destroy_requests', 'salvage_statistics',
    'sector_configurations', 'server_monitoring', 'shard_alerts', 'shard_alliances',
    'shard_chat_channels', 'shard_chat_messages', 'shard_events', 'shard_leaderboard_snapshots',
    'shard_leaderboards', 'shard_market_listings', 'shard_market_prices', 'shard_monitoring',
    'shard_players', 'shard_routing_rules', 'shard_scaling_config', 'shard_scaling_events',
    'ship_components', 'shop_bundles', 'shop_cosmetic_categories', 'shop_cosmetic_items',
    'shop_flash_sales', 'shop_item_analytics', 'shop_promotion_uses', 'shop_promotions',
    'shop_recommendations', 'shop_revenue_analytics', 'shop_security_logs', 'sms_service_settings',
    'status_maintenance_windows', 'system_logs', 'territory_control_log', 'universe_analytics',
    'universe_maintenance_tasks', 'universe_seeds'
]) AS name
ON CONFLICT (table_name) DO NOTHING;

-- Every table with its kind. "place" orders those of a universe: the rows that a
-- condition looks at come before the table with that condition. A table that fits
-- nowhere has no kind.
CREATE OR REPLACE FUNCTION universe_move_rules()
RETURNS TABLE (table_name TEXT, kind TEXT, place INTEGER, condition TEXT)
LANGUAGE plpgsql
STABLE
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
DECLARE
    known JSONB := '{}';
    found INTEGER;
    item RECORD;
BEGIN
    FOR item IN
        SELECT class.relname::TEXT AS name, exception.kind, exception.condition,
               EXISTS (SELECT 1 FROM pg_attribute
                       WHERE attrelid = class.oid AND attname = 'universe_id'
                         AND atttypid = 'BIGINT'::REGTYPE AND NOT attisdropped) AS has_universe
        FROM pg_class AS class
        LEFT JOIN universe_move_exceptions AS exception ON exception.table_name = class.relname
        WHERE class.relnamespace = 'public'::REGNAMESPACE
          AND class.relkind IN ('r', 'p') AND NOT class.relispartition
    LOOP
        IF item.kind IS NOT NULL OR item.has_universe THEN
            known := known || jsonb_build_object(item.name, jsonb_build_object(
                'kind', COALESCE(item.kind, 'universe'),
                'condition', COALESCE(item.condition,
                    CASE WHEN item.kind IS NULL THEN 'universe_id = ANY ($1)' END),
                'place', CASE WHEN item.name = 'universes' THEN 0 WHEN item.name = 'users' THEN 1
                              WHEN item.name = 'planets' THEN 2 WHEN item.name = 'moons' THEN 3
                              WHEN item.kind IS NULL THEN 4 ELSE 20 END));
        END IF;
    END LOOP;
    LOOP
        found := 0;
        FOR item IN
            -- One of the rows that a row must refer to; the account if there is one.
            SELECT DISTINCT ON (class.relname)
                   class.relname::TEXT AS name, field.attname::TEXT AS field,
                   parent.relname::TEXT AS parent, target.attname::TEXT AS target
            FROM pg_constraint AS key
            JOIN pg_class AS class ON class.oid = key.conrelid
            JOIN pg_class AS parent ON parent.oid = key.confrelid
            JOIN pg_attribute AS field ON field.attrelid = key.conrelid AND field.attnum = key.conkey[1]
            JOIN pg_attribute AS target
              ON target.attrelid = key.confrelid AND target.attnum = key.confkey[1]
            WHERE key.contype = 'f' AND cardinality(key.conkey) = 1 AND field.attnotnull
              AND class.relnamespace = 'public'::REGNAMESPACE AND NOT class.relispartition
              AND NOT known ? class.relname::TEXT
              AND known->(parent.relname::TEXT)->>'kind' = 'universe'
            ORDER BY class.relname, parent.relname <> 'users', field.attnum
        LOOP
            found := found + 1;
            known := known || jsonb_build_object(item.name, jsonb_build_object(
                'kind', 'universe',
                'place', GREATEST(5, (known->item.parent->>'place')::INTEGER + 1),
                'condition', format('%I IN (SELECT %I FROM public.%I WHERE %s)', item.field,
                                    item.target, item.parent, known->item.parent->>'condition')));
        END LOOP;
        EXIT WHEN found = 0;
    END LOOP;
    RETURN QUERY
        SELECT class.relname::TEXT, known->(class.relname::TEXT)->>'kind',
               (known->(class.relname::TEXT)->>'place')::INTEGER,
               known->(class.relname::TEXT)->>'condition'
        FROM pg_class AS class
        WHERE class.relnamespace = 'public'::REGNAMESPACE
          AND class.relkind IN ('r', 'p') AND NOT class.relispartition
        ORDER BY 3 NULLS LAST, 1;
END $$;

-- The universe and all that were merged into it, which have no players left.
CREATE OR REPLACE FUNCTION universe_with_merged(p_universe_id BIGINT)
RETURNS BIGINT[]
LANGUAGE SQL
STABLE
AS $$
    WITH RECURSIVE family (id) AS (
        SELECT id FROM universes WHERE id = p_universe_id
        UNION
        SELECT merged.id FROM universes AS merged JOIN family ON merged.merged_into = family.id
    )
    SELECT COALESCE(array_agg(id ORDER BY id), ARRAY[]::BIGINT[]) FROM family
$$;

-- What was here and is now elsewhere, so that a late question can be answered.
CREATE TABLE IF NOT EXISTS universe_departures (
    universe_id BIGINT PRIMARY KEY,
    move_id BIGINT NOT NULL,
    target_shard_id TEXT NOT NULL,
    row_count BIGINT NOT NULL,
    departed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
INSERT INTO universe_move_exceptions (table_name, kind) VALUES ('universe_departures', 'shard')
ON CONFLICT (table_name) DO NOTHING;
