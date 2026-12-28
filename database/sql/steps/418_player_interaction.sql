-- Session checks, token rotation and passive polling are not player input.
-- No historical session use is backfilled as a deliberate interaction.
ALTER TABLE auth_sessions ADD COLUMN IF NOT EXISTS last_interaction_at TIMESTAMPTZ;
