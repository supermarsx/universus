-- Only an aggregate survives the day. The short-lived keys below cannot
-- identify when someone looked at a profile within that UTC day.
ALTER TABLE users
    ADD COLUMN profile_views BIGINT NOT NULL DEFAULT 0 CHECK (profile_views >= 0),
    ADD COLUMN profile_view_visibility TEXT NOT NULL DEFAULT 'public'
        CHECK (profile_view_visibility IN ('off','private','public')),
    ADD COLUMN show_relationships BOOLEAN NOT NULL DEFAULT FALSE;

CREATE TABLE profile_daily_visits (
    visited_on DATE NOT NULL DEFAULT ((statement_timestamp() AT TIME ZONE 'UTC')::DATE),
    profile_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    viewer_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (visited_on, profile_id, viewer_id),
    CHECK (profile_id <> viewer_id)
);
CREATE INDEX profile_visits_owner ON profile_daily_visits (profile_id);
CREATE INDEX profile_visits_viewer ON profile_daily_visits (viewer_id);

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname='universus_app') THEN
        REVOKE UPDATE ON profile_daily_visits FROM universus_app;
        GRANT SELECT, INSERT, DELETE ON profile_daily_visits TO universus_app;
    END IF;
END $$;
