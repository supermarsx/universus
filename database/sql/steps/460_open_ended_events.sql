-- Keep finite instants for overlap checks, cache boundaries and production
-- history. Only a missing deadline uses this reserved UTC timestamp.
ALTER TABLE timed_player_events
    DROP CONSTRAINT timed_player_events_check,
    ADD CONSTRAINT timed_player_event_window CHECK (
        ends_at > starts_at AND (
            ends_at = TIMESTAMPTZ '9999-12-31 23:59:59+00'
            OR ends_at <= starts_at + interval '720 hours'
        )
    );
