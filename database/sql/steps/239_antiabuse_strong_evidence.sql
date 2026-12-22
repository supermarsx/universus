-- An automatic ban needs strong evidence, or a person who confirmed the finding
-- (ANT-005). Staff choose for each rule whether its findings are strong.
ALTER TABLE antiabuse_rule_versions
    ADD COLUMN IF NOT EXISTS strong_evidence BOOLEAN NOT NULL DEFAULT FALSE;
UPDATE antiabuse_rule_versions SET strong_evidence = TRUE WHERE rule_key = 'automation';
ALTER TABLE antiabuse_rule_versions
    DROP CONSTRAINT IF EXISTS antiabuse_rule_versions_strong_check;
ALTER TABLE antiabuse_rule_versions ADD CONSTRAINT antiabuse_rule_versions_strong_check
    CHECK (NOT strong_evidence
           OR rule_key NOT IN ('shared_access', 'alliance_treasury', 'repeated_violations',
                               'repeated_bans'));
-- Resources that went through a treasury are for a person to judge.
ALTER TABLE antiabuse_rule_versions
    DROP CONSTRAINT IF EXISTS antiabuse_rule_versions_treasury_check;
ALTER TABLE antiabuse_rule_versions ADD CONSTRAINT antiabuse_rule_versions_treasury_check
    CHECK (rule_key <> 'alliance_treasury' OR action IN ('note', 'flag'));

ALTER TABLE antiabuse_findings
    -- As the rule was when it found this.
    ADD COLUMN IF NOT EXISTS is_strong BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN IF NOT EXISTS verdict VARCHAR(10),
    ADD COLUMN IF NOT EXISTS verdict_reason VARCHAR(500),
    ADD COLUMN IF NOT EXISTS judged_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    ADD COLUMN IF NOT EXISTS judged_at TIMESTAMPTZ;
ALTER TABLE antiabuse_findings DROP CONSTRAINT IF EXISTS antiabuse_findings_verdict_check;
ALTER TABLE antiabuse_findings ADD CONSTRAINT antiabuse_findings_verdict_check
    CHECK (verdict IN ('confirmed', 'dismissed')
           AND verdict_reason IS NOT NULL AND judged_at IS NOT NULL
           OR verdict IS NULL AND verdict_reason IS NULL AND judged_at IS NULL
              AND judged_by IS NULL);
CREATE INDEX IF NOT EXISTS idx_antiabuse_findings_judged_by
    ON antiabuse_findings (judged_by) WHERE judged_by IS NOT NULL;

-- When the scan last looked. Two players are only looked at again when something
-- new has passed between them.
CREATE TABLE IF NOT EXISTS antiabuse_scan_state (
    only_row BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (only_row),
    looked_at TIMESTAMPTZ NOT NULL
);
