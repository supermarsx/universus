-- Orders belong to one side of one war, never to its public declaration.
ALTER TABLE alliance_wars
    ADD COLUMN IF NOT EXISTS attacker_orders TEXT NOT NULL DEFAULT '' CHECK (length(attacker_orders) <= 1000),
    ADD COLUMN IF NOT EXISTS defender_orders TEXT NOT NULL DEFAULT '' CHECK (length(defender_orders) <= 1000);
ALTER TABLE alliances ADD COLUMN IF NOT EXISTS publish_relations BOOLEAN NOT NULL DEFAULT FALSE;

-- No copy of intelligence. Departure revokes sharing, even after rejoining.
ALTER TABLE espionage_reports ADD COLUMN IF NOT EXISTS shared_alliance_id INTEGER;
ALTER TABLE espionage_reports DROP CONSTRAINT IF EXISTS espionage_sender_membership;
ALTER TABLE espionage_reports ADD CONSTRAINT espionage_sender_membership
    FOREIGN KEY (shared_alliance_id, spy_id) REFERENCES alliance_members(alliance_id, user_id)
    ON DELETE SET NULL (shared_alliance_id) DEFERRABLE INITIALLY DEFERRED;
CREATE INDEX IF NOT EXISTS espionage_shared_alliance
    ON espionage_reports (shared_alliance_id, created_at DESC, id DESC)
    WHERE shared_alliance_id IS NOT NULL;
