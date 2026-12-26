-- Existing players are never put into the queue by a policy change.
ALTER TABLE universes ADD COLUMN IF NOT EXISTS approval_required BOOLEAN NOT NULL DEFAULT FALSE,
  ADD COLUMN IF NOT EXISTS signup_announcement TEXT NOT NULL DEFAULT '' CHECK (char_length(signup_announcement) <= 1000);
ALTER TABLE users ADD COLUMN IF NOT EXISTS registration_review TEXT
  CHECK (registration_review IN ('pending','approved','rejected'));
CREATE INDEX IF NOT EXISTS registration_review_queue ON users (universe_id, registration_review, id)
  WHERE registration_review IS NOT NULL;
