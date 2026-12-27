-- Public and opt-in. Never infer from login or billing information.
ALTER TABLE users ADD COLUMN IF NOT EXISTS profile_flag TEXT
    CHECK (profile_flag ~ '^[A-Z]{2}$');
