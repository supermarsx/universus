-- The directory: which shard holds which universe, and one entry per account so
-- that names and addresses are unique across shards (SHD-004 to SHD-007).
--
-- Every database gets these tables. Only the one the services use as directory
-- fills them: with one shard, that is the game database itself.

CREATE TABLE directory_identity (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
    -- Set by the first service that uses this directory, not here: a restored
    -- or copied database must not claim to be two directories.
    directory_id UUID NOT NULL DEFAULT gen_random_uuid(),
    -- Tells whether the key of email_hmac is still the one in use.
    email_key_check BYTEA NOT NULL CHECK (octet_length(email_key_check) = 32),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE directory_shards (
    shard_id TEXT PRIMARY KEY CHECK (shard_id ~ '^[a-z0-9][a-z0-9-]{0,62}$'),
    -- New universes of shard n get ids from n * 1,000,000 on.
    ordinal INTEGER NOT NULL UNIQUE CHECK (ordinal BETWEEN 0 AND 2000),
    state TEXT NOT NULL DEFAULT 'active' CHECK (state IN ('active', 'draining')),
    -- When every account of the shard had an entry for the first time.
    synced_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE directory_universes (
    universe_id BIGINT PRIMARY KEY CHECK (universe_id > 0),
    shard_id TEXT NOT NULL REFERENCES directory_shards (shard_id) ON DELETE RESTRICT,
    placed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX idx_directory_universes_shard ON directory_universes (shard_id);

-- The shard of an account is that of its universe.
CREATE TABLE directory_accounts (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    username_normalized TEXT NOT NULL UNIQUE,
    -- Keyed: the directory holds no address in plain text.
    email_hmac BYTEA NOT NULL UNIQUE CHECK (octet_length(email_hmac) = 32),
    universe_id BIGINT NOT NULL REFERENCES directory_universes (universe_id) ON DELETE RESTRICT,
    -- Absent while the name is only reserved.
    user_id INTEGER,
    reservation TEXT,
    reserved_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (universe_id, user_id),
    CHECK ((user_id IS NULL) = (reservation IS NOT NULL))
);
CREATE INDEX idx_directory_accounts_reserved ON directory_accounts (reserved_at)
    WHERE user_id IS NULL;

-- Addresses an account is about to take ('change'), or can still take back
-- through an undo link ('undo'). Nobody else may use them meanwhile.
CREATE TABLE directory_email_claims (
    email_hmac BYTEA PRIMARY KEY CHECK (octet_length(email_hmac) = 32),
    universe_id BIGINT NOT NULL REFERENCES directory_universes (universe_id) ON DELETE RESTRICT,
    user_id INTEGER NOT NULL,
    purpose TEXT NOT NULL CHECK (purpose IN ('change', 'undo')),
    expires_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX idx_directory_email_claims_account ON directory_email_claims (universe_id, user_id);
