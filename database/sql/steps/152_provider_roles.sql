-- Staff roles from groups of a sign-in provider (IDN-028).
--
-- Such a grant names its provider and always ends by itself, so nobody keeps a
-- role by staying away. Superadmin cannot have an end (step 138), so a provider
-- can never give it, whatever the settings say.

ALTER TABLE staff_role_grants
    ADD COLUMN provider TEXT CHECK (provider ~ '^[a-z]{1,20}$'),
    ADD CONSTRAINT staff_role_grants_provider_ends
        CHECK (provider IS NULL OR expires_at IS NOT NULL);
COMMENT ON COLUMN staff_role_grants.provider IS
    'Set by the groups of this sign-in provider and renewed at each sign-in there. NULL: given by staff.';

ALTER TABLE staff_audit_log DROP CONSTRAINT staff_audit_log_source_check;
ALTER TABLE staff_audit_log ADD CONSTRAINT staff_audit_log_source_check
    CHECK (source IN ('admin', 'host', 'database', 'mcp', 'provider'));
