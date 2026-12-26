-- One pending receiving proof per account. The digest includes the two
-- account IDs, universes and auth epochs. No bearer secret is persisted.
ALTER TABLE users
    ADD COLUMN IF NOT EXISTS prize_proof_hash BYTEA,
    ADD COLUMN IF NOT EXISTS prize_proof_until TIMESTAMPTZ;

-- The original award remains part of the final standings. Transfers do not
-- create a second season award or change a winner's rank.
ALTER TABLE ladder_entries
    ADD COLUMN IF NOT EXISTS reward_transferred_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS reward_destination_universe BIGINT;
