-- The services read which steps ran, and nothing more (ADM-016). Step 157 gave
-- them every right on every table that was there, so also on the record of the
-- migrations: whoever took over a service could have a step run again, or hide
-- that one is missing. The history of the settings is only ever added to.
--
-- Which rights the services have on each table is listed in
-- crates/platform-db/tests/service_role_rights.txt.
DO $$
DECLARE
    record_of_migrations TEXT;
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'universus_app') THEN
        -- Step 157 has said that the services use the owner of the tables.
        RETURN;
    END IF;
    -- The last two are kept by database/scripts/migrate-db.sh alone.
    FOREACH record_of_migrations IN ARRAY ARRAY[
        'universus_schema_migrations', 'universus_schema_migration_runs',
        'universus_schema_migration_attempts'
    ] LOOP
        IF to_regclass('public.' || record_of_migrations) IS NOT NULL THEN
            EXECUTE format('REVOKE ALL ON %I FROM universus_app', record_of_migrations);
            EXECUTE format('GRANT SELECT ON %I TO universus_app', record_of_migrations);
        END IF;
    END LOOP;
    REVOKE UPDATE, DELETE ON config_change_history FROM universus_app;
    -- The audit logs from before step 137, which are only read now.
    REVOKE UPDATE, DELETE ON admin_audit_log, admin_audit_logs FROM universus_app;
    -- An erasure takes the address out of its entries, but none is deleted.
    REVOKE DELETE ON security_audit_logs FROM universus_app;
END $$;
