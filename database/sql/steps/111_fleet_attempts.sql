-- Bounded attempts for fleets that cannot be resolved (FLT-018).
--
-- failed_attempts counts failures of the current phase. retry_at holds the
-- fleet out of the due list, so it cannot fill a claim batch. An attempt that
-- began and never ended (resolution_started_at set, lease expired) was lost
-- with its worker and counts too; a lease that was only claimed does not.

ALTER TABLE fleets
    ADD COLUMN IF NOT EXISTS failed_attempts INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS retry_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS resolution_started_at TIMESTAMPTZ;
ALTER TABLE fleets DROP CONSTRAINT IF EXISTS fleets_failed_attempts_valid;
ALTER TABLE fleets ADD CONSTRAINT fleets_failed_attempts_valid CHECK (failed_attempts >= 0);

CREATE INDEX IF NOT EXISTS idx_fleets_next_attempt
    ON fleets ((COALESCE(retry_at, phase_due_at)), id)
    WHERE status IN ('outbound', 'holding', 'returning');
CREATE INDEX IF NOT EXISTS idx_fleets_started_attempt
    ON fleets (id)
    WHERE resolution_started_at IS NOT NULL;

-- Every phase starts with a clean count, whichever statement moved the fleet.
CREATE OR REPLACE FUNCTION reset_fleet_attempts()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.failed_attempts := 0;
    NEW.retry_at := NULL;
    NEW.resolution_started_at := NULL;
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS fleets_reset_attempts ON fleets;
CREATE TRIGGER fleets_reset_attempts
BEFORE UPDATE ON fleets
FOR EACH ROW WHEN (NEW.phase_generation IS DISTINCT FROM OLD.phase_generation)
EXECUTE FUNCTION reset_fleet_attempts();
