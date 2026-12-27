-- Keep at most an hour's worth of admission timestamps. No question text.
ALTER TABLE users ADD COLUMN IF NOT EXISTS helpbot_requests BIGINT[] NOT NULL
    DEFAULT ARRAY[]::BIGINT[] CHECK (cardinality(helpbot_requests) <= 60);
