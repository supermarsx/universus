-- Both directions share the same active slot, due indexes and live events.
-- Existing orders and new orders from older writers are all upgrades.
ALTER TABLE construction_queue
    ADD COLUMN IF NOT EXISTS is_demolition BOOLEAN NOT NULL DEFAULT FALSE;
COMMENT ON COLUMN construction_queue.is_demolition IS
    'When true, level is the remaining level after removing one level.';

-- Retain historical upgrade rows even when their target was never classified.
-- Only demolition can have an open order with target zero.
ALTER TABLE construction_queue
    DROP CONSTRAINT IF EXISTS construction_queue_level_positive,
    DROP CONSTRAINT IF EXISTS construction_queue_waiting_valid,
    ADD CONSTRAINT construction_queue_level_positive CHECK (
        CASE WHEN is_demolition THEN level >= 0
             ELSE status NOT IN ('queued', 'processing', 'waiting') OR level > 0
        END
    ),
    ADD CONSTRAINT construction_queue_waiting_valid CHECK (
        status <> 'waiting' OR
        (location_type = 'planet' AND planet_id IS NOT NULL AND moon_id IS NULL) OR
        (location_type = 'moon' AND moon_id IS NOT NULL AND planet_id IS NULL)
    );

-- A decrease does not establish a new highest building level.
DROP TRIGGER IF EXISTS game_event_building ON construction_queue;
CREATE TRIGGER game_event_building AFTER UPDATE OF status ON construction_queue FOR EACH ROW
    WHEN (NOT NEW.is_demolition AND NEW.status = 'completed' AND OLD.status IS DISTINCT FROM NEW.status)
    EXECUTE FUNCTION note_building();
