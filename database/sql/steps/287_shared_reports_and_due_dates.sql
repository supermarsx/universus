-- Battle reports for the alliance (CMB-018), and the day by which a privacy
-- request must be answered (PRV-018).

-- ---------------------------------------------------------------------------
-- Sharing a battle report
-- ---------------------------------------------------------------------------

-- Somebody who fought shows the report to the alliance they are in. It ends when
-- they take it back, leave the alliance or erase the account.
CREATE TABLE IF NOT EXISTS combat_report_shares (
    report_id INTEGER NOT NULL REFERENCES combat_reports (id) ON DELETE CASCADE,
    shared_by INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    alliance_id INTEGER NOT NULL REFERENCES alliances (id) ON DELETE CASCADE,
    universe_id BIGINT NOT NULL
        REFERENCES universes (id) ON DELETE CASCADE DEFERRABLE INITIALLY IMMEDIATE,
    shared_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (report_id, shared_by)
);
CREATE INDEX IF NOT EXISTS idx_combat_report_shares_alliance
    ON combat_report_shares (alliance_id, report_id DESC);
CREATE INDEX IF NOT EXISTS idx_combat_report_shares_shared_by ON combat_report_shares (shared_by);
CREATE INDEX IF NOT EXISTS idx_combat_report_shares_universe ON combat_report_shares (universe_id);
COMMENT ON TABLE combat_report_shares IS
    'Battle reports that a participant shows to the alliance. Personal data of that participant.';

-- Which reports the alliance of a player shows to them, and who shared each. The
-- one who shared must still be in the alliance and be allowed to read the report.
-- Of several the first counts.
CREATE OR REPLACE FUNCTION combat_reports_shared_with(p_user_id INTEGER)
RETURNS TABLE (report_id INTEGER, shared_by INTEGER) LANGUAGE SQL STABLE AS $$
    SELECT DISTINCT ON (share.report_id) share.report_id, share.shared_by
    FROM alliance_members AS reader
    JOIN combat_report_shares AS share ON share.alliance_id = reader.alliance_id
    JOIN alliance_members AS owner
        ON owner.alliance_id = share.alliance_id AND owner.user_id = share.shared_by
    WHERE reader.user_id = p_user_id
      AND share.report_id IN (SELECT combat_reports_readable_by(share.shared_by))
    ORDER BY share.report_id, share.shared_at, share.shared_by
$$;

-- ---------------------------------------------------------------------------
-- By when a privacy request must be answered
-- ---------------------------------------------------------------------------

-- The law gives one month and allows two more in difficult cases.
ALTER TABLE privacy_retention_settings
    ADD COLUMN IF NOT EXISTS request_due_months INTEGER NOT NULL DEFAULT 1
        CHECK (request_due_months BETWEEN 1 AND 3);
COMMENT ON COLUMN privacy_retention_settings.request_due_months IS
    'Months in which a privacy request must be answered. One without a setting.';

CREATE OR REPLACE FUNCTION privacy_request_due_months(target_universe_id BIGINT)
RETURNS INTEGER LANGUAGE SQL STABLE AS $$
    SELECT COALESCE((SELECT request_due_months FROM privacy_retention_settings
                     WHERE universe_id = target_universe_id ORDER BY id DESC LIMIT 1), 1)
$$;

-- Fixed when the request is made: a later setting does not move a promised day.
ALTER TABLE gdpr_requests ADD COLUMN IF NOT EXISTS due_at TIMESTAMPTZ;
UPDATE gdpr_requests SET due_at = requested_at + INTERVAL '1 month' WHERE due_at IS NULL;

CREATE OR REPLACE FUNCTION privacy_set_request_due_date()
RETURNS TRIGGER AS $$
BEGIN
    NEW.due_at := NEW.requested_at
        + make_interval(months => privacy_request_due_months(NEW.universe_id));
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS privacy_request_due_date ON gdpr_requests;
CREATE TRIGGER privacy_request_due_date
    BEFORE INSERT ON gdpr_requests
    FOR EACH ROW EXECUTE FUNCTION privacy_set_request_due_date();
ALTER TABLE gdpr_requests ALTER COLUMN due_at SET NOT NULL;

-- A request on legal hold has had its answer: it has to wait.
CREATE OR REPLACE FUNCTION privacy_request_is_overdue(
    p_due_at TIMESTAMPTZ, p_status TEXT, p_held BOOLEAN)
RETURNS BOOLEAN LANGUAGE SQL STABLE AS $$
    SELECT p_due_at < now() AND NOT p_held
       AND p_status NOT IN ('completed', 'cancelled', 'rejected')
$$;
CREATE INDEX IF NOT EXISTS idx_gdpr_requests_due
    ON gdpr_requests (due_at) WHERE status NOT IN ('completed', 'cancelled', 'rejected');
COMMENT ON COLUMN gdpr_requests.due_at IS
    'By when the request must be answered. Fixed when it was made.';
