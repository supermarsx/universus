-- Superadmins hold '*'. Only interactive superadmin sessions can use this
-- right, even if another role obtains the permission by configuration.
INSERT INTO permissions(name, description) VALUES
 ('user:verify_email', 'Confirm the current email address after independent verification (superadmin only)')
ON CONFLICT DO NOTHING;

-- Explicitly locking the admin site invalidates proof reuse there, without
-- changing the lifetime or assurance of the underlying player session.
ALTER TABLE auth_sessions ADD COLUMN IF NOT EXISTS staff_locked_at TIMESTAMPTZ;
