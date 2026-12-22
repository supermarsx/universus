-- Building, research and unit orders that fail, wait, or are cancelled.
--
-- `failed` orders keep their reason and say whether their cost was returned
-- (`paid`) or still has to be (`owed`, because the planet row itself could not
-- be updated). `next_attempt_at` spaces out retries of an order or a refund.

ALTER TABLE construction_queue
    ADD COLUMN IF NOT EXISTS attempts INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS next_attempt_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS failure_reason TEXT,
    ADD COLUMN IF NOT EXISTS refund_state VARCHAR(10),
    ADD COLUMN IF NOT EXISTS refunded_at TIMESTAMPTZ;

ALTER TABLE research_queue
    ADD COLUMN IF NOT EXISTS attempts INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS next_attempt_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS failure_reason TEXT,
    ADD COLUMN IF NOT EXISTS refund_state VARCHAR(10),
    ADD COLUMN IF NOT EXISTS refunded_at TIMESTAMPTZ;

-- Units are delivered one after another. `delivered_quantity` counts those
-- already on the planet and `next_unit_at` is when the next one is finished.
ALTER TABLE shipyard_queue
    ADD COLUMN IF NOT EXISTS attempts INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS next_attempt_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS failure_reason TEXT,
    ADD COLUMN IF NOT EXISTS refund_state VARCHAR(10),
    ADD COLUMN IF NOT EXISTS refunded_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS delivered_quantity BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS next_unit_at TIMESTAMP;

-- Orders completed before this step delivered everything at once.
UPDATE shipyard_queue
SET delivered_quantity = quantity
WHERE status = 'completed' AND quantity > 0 AND delivered_quantity = 0;

UPDATE shipyard_queue
SET next_unit_at = start_time + (end_time - start_time) / quantity::DOUBLE PRECISION
WHERE status = 'queued' AND quantity > 0 AND end_time > start_time AND next_unit_at IS NULL;

DO $$
DECLARE
    queue TEXT;
BEGIN
    FOREACH queue IN ARRAY ARRAY['construction_queue', 'research_queue', 'shipyard_queue'] LOOP
        IF NOT EXISTS (
            SELECT 1 FROM pg_constraint
            WHERE conname = queue || '_refund_state_valid' AND conrelid = queue::REGCLASS
        ) THEN
            EXECUTE format(
                'ALTER TABLE %I ADD CONSTRAINT %I
                 CHECK (refund_state IS NULL OR refund_state IN (''paid'', ''owed''))',
                queue, queue || '_refund_state_valid'
            );
        END IF;
    END LOOP;

    -- One order per location is active; later ones wait for it. `waiting` is a
    -- separate status, so the unique index on active orders keeps its meaning.
    ALTER TABLE shipyard_queue DROP CONSTRAINT IF EXISTS shipyard_queue_status_valid;
    ALTER TABLE shipyard_queue
        ADD CONSTRAINT shipyard_queue_status_valid
        CHECK (status IN (
            'queued', 'processing', 'completed', 'failed', 'cancelled',
            'legacy_unclassified', 'stale_processing', 'waiting'
        ));
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'shipyard_queue_waiting_valid'
    ) THEN
        ALTER TABLE shipyard_queue
            ADD CONSTRAINT shipyard_queue_waiting_valid CHECK (
                status <> 'waiting' OR (
                    quantity > 0 AND (
                        (location_type = 'planet' AND planet_id IS NOT NULL AND moon_id IS NULL) OR
                        (location_type = 'moon' AND moon_id IS NOT NULL AND planet_id IS NULL)
                    )
                )
            );
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'shipyard_queue_delivered_valid'
    ) THEN
        ALTER TABLE shipyard_queue
            ADD CONSTRAINT shipyard_queue_delivered_valid CHECK (
                delivered_quantity >= 0 AND
                (delivered_quantity = 0 OR delivered_quantity <= quantity)
            );
    END IF;
END $$;

CREATE INDEX IF NOT EXISTS idx_shipyard_queue_next_unit
    ON shipyard_queue ((LEAST(end_time, next_unit_at)), id)
    WHERE location_type = 'planet' AND planet_id IS NOT NULL AND status = 'queued';
CREATE INDEX IF NOT EXISTS idx_shipyard_queue_waiting
    ON shipyard_queue (planet_id, id)
    WHERE location_type = 'planet' AND planet_id IS NOT NULL AND status = 'waiting';

CREATE INDEX IF NOT EXISTS idx_construction_queue_refund_owed
    ON construction_queue (next_attempt_at) WHERE refund_state = 'owed';
CREATE INDEX IF NOT EXISTS idx_research_queue_refund_owed
    ON research_queue (next_attempt_at) WHERE refund_state = 'owed';
CREATE INDEX IF NOT EXISTS idx_shipyard_queue_refund_owed
    ON shipyard_queue (next_attempt_at) WHERE refund_state = 'owed';
