-- Keep the creation receipt valid after a bot changes its asking price.
-- A bot resolves its previous turn before it can reprice again.
ALTER TABLE market_listings
    ADD COLUMN IF NOT EXISTS original_wanted_amount BIGINT,
    ADD COLUMN IF NOT EXISTS repriced_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS reprice_command_id VARCHAR(64);

CREATE UNIQUE INDEX IF NOT EXISTS idx_market_listings_reprice_command
    ON market_listings (seller_id, reprice_command_id) WHERE reprice_command_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_market_listings_universe_accepted
    ON market_listings (universe_id, accepted_at DESC, id DESC) WHERE accepted_at IS NOT NULL;
