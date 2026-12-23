-- Indexes that the load run (tests/load) showed to be missing.
--
-- The daily deletion takes the oldest rows of a table in batches. Step 271 gave
-- each table an index on its time, but offers of the market are kept from their
-- end and not from their beginning, and the log of activities had been left out.
-- Each batch read and sorted every old row of these two tables.

CREATE INDEX IF NOT EXISTS idx_market_listings_ended ON market_listings (ended_at)
    WHERE ended_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_player_activity_log_time ON player_activity_log (created_at);
