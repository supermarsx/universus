-- Each side can independently originate in a reviewed trade-chat quote.
-- Keep retries on the existing listing through delivery, cancellation and moves.
ALTER TABLE market_listings
    ADD COLUMN IF NOT EXISTS auto_seller_fingerprint BYTEA,
    ADD COLUMN IF NOT EXISTS auto_buyer_fingerprint BYTEA;

CREATE UNIQUE INDEX IF NOT EXISTS market_auto_buyer_command
    ON market_listings(buyer_id, buyer_command_id)
    WHERE auto_buyer_fingerprint IS NOT NULL;
CREATE INDEX IF NOT EXISTS market_reciprocal_open
    ON market_listings(universe_id, offered_resource, offered_amount, wanted_resource,
                       wanted_amount, created_at, id) WHERE status = 'open';
