-- Platform rule history is copied between shards. Keep local revisions with
-- the universe instead. Use a distinct version range so each finding's
-- universe, rule key and version still uniquely identify the rule in force.
CREATE TABLE IF NOT EXISTS universe_antiabuse_rule_versions (
    LIKE antiabuse_rule_versions INCLUDING DEFAULTS INCLUDING CONSTRAINTS,
    universe_id BIGINT NOT NULL REFERENCES universes(id),
    PRIMARY KEY (universe_id, rule_key, version),
    FOREIGN KEY (changed_by) REFERENCES users(id) ON DELETE SET NULL,
    CHECK (version > 1000000000)
);
CREATE INDEX IF NOT EXISTS universe_antiabuse_changed_by
    ON universe_antiabuse_rule_versions (changed_by) WHERE changed_by IS NOT NULL;
DROP TRIGGER IF EXISTS antiabuse_rules_need_confirmation ON universe_antiabuse_rule_versions;
CREATE TRIGGER antiabuse_rules_need_confirmation
    BEFORE INSERT OR UPDATE OF rule_key, action, strong_evidence ON universe_antiabuse_rule_versions
    FOR EACH ROW EXECUTE FUNCTION antiabuse_rules_need_confirmation();
