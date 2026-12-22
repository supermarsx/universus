-- Evidence of privacy requests and of deliveries is kept six months, not six
-- years and not 400 days (RET-003, decided by the user). This includes rows
-- from before step 118.

UPDATE gdpr_requests
SET evidence_retention_months = 6,
    retention_until = COALESCE(completed_at, cancelled_at, updated_at, requested_at)
                      + INTERVAL '6 months'
WHERE evidence_retention_months IS NULL;

-- A period above six months can only be from a database that was changed by hand.
-- It stays, but the default of new delivery records follows the rule.
ALTER TABLE communication_outbox_events
    ALTER COLUMN retention_until SET DEFAULT (now() + INTERVAL '6 months');
ALTER TABLE communication_control_events
    ALTER COLUMN retention_until SET DEFAULT (now() + INTERVAL '6 months');

-- An export larger than one file has several, and each is downloaded once
-- (PRV-004).
ALTER TABLE privacy_export_artifacts
    ADD COLUMN IF NOT EXISTS part INTEGER NOT NULL DEFAULT 1 CHECK (part BETWEEN 1 AND 64);
ALTER TABLE privacy_export_artifacts
    DROP CONSTRAINT IF EXISTS privacy_export_artifacts_request_id_key;
CREATE UNIQUE INDEX IF NOT EXISTS privacy_export_artifacts_one_per_part
    ON privacy_export_artifacts (request_id, part);
