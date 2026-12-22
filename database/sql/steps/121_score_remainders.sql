-- A point is 1,000 resources. The remainders keep what does not fill a point,
-- so that losing a unit takes back exactly what building it gave.
ALTER TABLE player_scores
    ADD COLUMN IF NOT EXISTS economy_remainder INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS research_remainder INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS military_remainder INTEGER NOT NULL DEFAULT 0;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'player_scores_remainders_valid'
    ) THEN
        ALTER TABLE player_scores
            ADD CONSTRAINT player_scores_remainders_valid CHECK (
                economy_remainder BETWEEN 0 AND 999 AND
                research_remainder BETWEEN 0 AND 999 AND
                military_remainder BETWEEN 0 AND 999
            );
    END IF;
END $$;

-- Notices for finished units and for orders that failed. Step 108 also adds the
-- first of them.
INSERT INTO notification_types (type_name, category, description, default_priority, icon) VALUES
('shipyard_complete', 'resource', 'Ships or defences completed', 1, 'building'),
('order_failed', 'resource', 'An order failed and its cost was returned', 3, 'alert')
ON CONFLICT (type_name) DO NOTHING;
