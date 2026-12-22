-- A database role for the services that can use the data and nothing else (ADM-016).
--
-- The triggers of step 137 stop every UPDATE, and every DELETE of recent
-- entries, but the owner of a table can switch triggers off. The services should
-- therefore not sign in as the owner. Give them a login role that is a member:
--     CREATE ROLE universus_service LOGIN PASSWORD '...' IN ROLE universus_app;
-- Migrations keep running as the owner. On a server where this step may not
-- create roles, create universus_app beforehand and run it again by hand.
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'universus_app') THEN
        BEGIN
            CREATE ROLE universus_app NOLOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE;
        EXCEPTION
            WHEN duplicate_object OR unique_violation THEN NULL;
            WHEN insufficient_privilege THEN
                RAISE WARNING 'the role universus_app was not created: the services will use the owner of the tables';
                RETURN;
        END;
    END IF;
    GRANT USAGE ON SCHEMA public TO universus_app;
    GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO universus_app;
    GRANT USAGE, SELECT, UPDATE ON ALL SEQUENCES IN SCHEMA public TO universus_app;
    GRANT EXECUTE ON ALL FUNCTIONS IN SCHEMA public TO universus_app;
    -- Tables of later steps.
    ALTER DEFAULT PRIVILEGES IN SCHEMA public
        GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO universus_app;
    ALTER DEFAULT PRIVILEGES IN SCHEMA public
        GRANT USAGE, SELECT, UPDATE ON SEQUENCES TO universus_app;
    -- The retention job deletes entries whose time is over; the trigger refuses
    -- any other. Nobody changes one.
    REVOKE UPDATE ON staff_audit_log FROM universus_app;
END;
$$;
