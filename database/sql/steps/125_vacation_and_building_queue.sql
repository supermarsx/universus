-- Migration 125: orders that pause in vacation, and buildings that wait
--
-- An open order with `paused_at` does not progress. At the end of the vacation
-- its times move by the length of the pause and `paused_at` is cleared.

ALTER TABLE construction_queue ADD COLUMN IF NOT EXISTS paused_at TIMESTAMP;
ALTER TABLE research_queue ADD COLUMN IF NOT EXISTS paused_at TIMESTAMP;
ALTER TABLE shipyard_queue ADD COLUMN IF NOT EXISTS paused_at TIMESTAMP;

-- Planets whose laboratories take part through the research network.
ALTER TABLE research_queue
    ADD COLUMN IF NOT EXISTS linked_planet_ids INTEGER[] NOT NULL DEFAULT '{}';

-- One building per planet is under construction; the next ones wait for it.
ALTER TABLE construction_queue DROP CONSTRAINT IF EXISTS construction_queue_status_valid;
ALTER TABLE construction_queue ADD CONSTRAINT construction_queue_status_valid
    CHECK (status IN (
        'queued', 'processing', 'completed', 'failed', 'cancelled',
        'legacy_unclassified', 'stale_processing', 'waiting'
    ));
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'construction_queue_waiting_valid'
    ) THEN
        ALTER TABLE construction_queue
            ADD CONSTRAINT construction_queue_waiting_valid CHECK (
                status <> 'waiting' OR (
                    level > 0 AND (
                        (location_type = 'planet' AND planet_id IS NOT NULL AND moon_id IS NULL) OR
                        (location_type = 'moon' AND moon_id IS NOT NULL AND planet_id IS NULL)
                    )
                )
            );
    END IF;
END $$;
CREATE INDEX IF NOT EXISTS idx_construction_queue_waiting
    ON construction_queue (planet_id, id) WHERE status = 'waiting';

UPDATE config_parameters
SET description = 'Largest number of buildings in the queue of one planet, including the one under construction'
WHERE parameter_key = 'buildings.max_queue_size';
