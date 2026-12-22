-- The anti-cheat scan works in slices of less than a second, so that fleets and
-- orders never wait for it. Its place is kept here: what a slice found and how
-- far it came are one transaction, so a worker that dies neither skips nor
-- repeats anything.
ALTER TABLE antiabuse_scan_state
    -- The pass under way looks at what happened between these. looked_at is the
    -- end of the last finished one.
    ADD COLUMN IF NOT EXISTS pass_from TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS pass_until TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS stage VARCHAR(20),
    -- Everything up to this account or alliance is done in this stage.
    ADD COLUMN IF NOT EXISTS done_until INTEGER NOT NULL DEFAULT 0,
    -- How many are looked at in one transaction. Follows the time that takes.
    ADD COLUMN IF NOT EXISTS batch INTEGER NOT NULL DEFAULT 20;
ALTER TABLE antiabuse_scan_state DROP CONSTRAINT IF EXISTS antiabuse_scan_state_pass_check;
ALTER TABLE antiabuse_scan_state ADD CONSTRAINT antiabuse_scan_state_pass_check
    CHECK (num_nonnulls(pass_from, pass_until, stage) IN (0, 3) AND batch > 0);

-- Everything between two players, whoever sent it, and one player's orders.
CREATE INDEX IF NOT EXISTS idx_fleets_transport_pairs
    ON fleets ((LEAST(user_id, target_owner_id)), arrival_resolved_at)
    WHERE mission_type = 'transport' AND target_owner_id <> user_id;
CREATE INDEX IF NOT EXISTS idx_market_listings_pairs
    ON market_listings ((LEAST(seller_id, buyer_id)), accepted_at)
    WHERE accepted_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_fleets_user_departed ON fleets (user_id, departed_at);
CREATE INDEX IF NOT EXISTS idx_research_queue_user_start ON research_queue (user_id, start_time);
CREATE INDEX IF NOT EXISTS idx_shipyard_queue_planet_ordered
    ON shipyard_queue (planet_id, ordered_at) WHERE ordered_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_shipyard_queue_moon_ordered
    ON shipyard_queue (moon_id, ordered_at) WHERE moon_id IS NOT NULL AND ordered_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_auth_sessions_user_used ON auth_sessions (user_id, last_used_at);
CREATE INDEX IF NOT EXISTS idx_alliance_treasury_entries_known
    ON alliance_treasury_entries (alliance_id, created_at);
-- For the scan of all players at once, which is gone.
DROP INDEX IF EXISTS idx_fleets_departed;
DROP INDEX IF EXISTS idx_research_queue_start;
DROP INDEX IF EXISTS idx_shipyard_queue_ordered;
DROP INDEX IF EXISTS idx_fleets_transports_resolved;
DROP INDEX IF EXISTS idx_auth_sessions_last_used;

-- The queue job asks for these every few seconds, and read whole tables of
-- finished orders for it while fleets waited.
CREATE INDEX IF NOT EXISTS idx_construction_queue_processing
    ON construction_queue (id) WHERE status = 'processing';
CREATE INDEX IF NOT EXISTS idx_research_queue_processing
    ON research_queue (id) WHERE status = 'processing';
CREATE INDEX IF NOT EXISTS idx_shipyard_queue_processing
    ON shipyard_queue (id) WHERE status = 'processing';
CREATE INDEX IF NOT EXISTS idx_construction_queue_waiting_anywhere
    ON construction_queue (id) WHERE status = 'waiting';
CREATE INDEX IF NOT EXISTS idx_shipyard_queue_waiting_anywhere
    ON shipyard_queue (id) WHERE status = 'waiting';

-- A confirmation leads to a ban only if somebody who may ban says so, with a
-- fresh proof of who they are. Until then the ban waits.
ALTER TABLE antiabuse_findings
    ADD COLUMN IF NOT EXISTS ban_released_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    ADD COLUMN IF NOT EXISTS ban_released_at TIMESTAMPTZ;
ALTER TABLE antiabuse_findings DROP CONSTRAINT IF EXISTS antiabuse_findings_release_check;
ALTER TABLE antiabuse_findings ADD CONSTRAINT antiabuse_findings_release_check
    CHECK (ban_released_at IS NULL AND ban_released_by IS NULL
           OR ban_released_at IS NOT NULL AND verdict IS NOT DISTINCT FROM 'confirmed');
CREATE INDEX IF NOT EXISTS idx_antiabuse_findings_released_by
    ON antiabuse_findings (ban_released_by) WHERE ban_released_by IS NOT NULL;
