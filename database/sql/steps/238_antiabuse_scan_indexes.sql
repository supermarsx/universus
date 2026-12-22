-- The anti-cheat scan reads what all players ordered in the last days.
--
-- start_time says when work on an order began. One that waited in the shipyard
-- begins by itself when the one before it ends, so equal orders follow each
-- other like a clock without anybody being there. ordered_at is when the player
-- gave the order. It is not known for older rows, which are left out.
ALTER TABLE shipyard_queue ADD COLUMN IF NOT EXISTS ordered_at TIMESTAMPTZ;
ALTER TABLE shipyard_queue ALTER COLUMN ordered_at SET DEFAULT now();
COMMENT ON COLUMN shipyard_queue.ordered_at IS
    'When the player gave the order. NULL for orders from before this column.';

CREATE INDEX IF NOT EXISTS idx_shipyard_queue_ordered
    ON shipyard_queue (ordered_at) WHERE ordered_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_research_queue_start ON research_queue (start_time);
CREATE INDEX IF NOT EXISTS idx_fleets_departed ON fleets (departed_at);
-- Which treasuries to look at.
CREATE INDEX IF NOT EXISTS idx_alliance_treasury_entries_taken
    ON alliance_treasury_entries (created_at) WHERE kind IN ('withdrawal', 'payout');
