-- Personal vacation plans. A blocked start stays pending until the next check.
-- With both dates cleared, blocked means the planned window was missed.
ALTER TABLE users
    ADD COLUMN IF NOT EXISTS vacation_scheduled_start_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS vacation_scheduled_end_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS vacation_schedule_blocked BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN IF NOT EXISTS vacation_schedule_retry_at TIMESTAMPTZ;

CREATE INDEX IF NOT EXISTS users_vacations_due
    ON users (COALESCE(vacation_schedule_retry_at, vacation_scheduled_start_at,
                       vacation_scheduled_end_at), id)
    WHERE vacation_scheduled_start_at IS NOT NULL OR vacation_scheduled_end_at IS NOT NULL;
