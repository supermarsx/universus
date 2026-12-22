-- Migration 131: pacts and wars between alliances
--
-- A pact is one row of diplomatic_relations with status 'alliance' and the
-- lower alliance number first. A war is one row of alliance_wars. Proposals ask
-- for a pact ('alliance') or for peace ('neutral').

UPDATE diplomatic_proposals SET status = 'expired' WHERE status = 'pending' OR status IS NULL;
ALTER TABLE diplomatic_proposals
    ALTER COLUMN status SET NOT NULL,
    ADD CONSTRAINT diplomatic_proposals_two_sides CHECK (from_alliance_id <> to_alliance_id);
CREATE UNIQUE INDEX IF NOT EXISTS diplomatic_proposals_one_pending
    ON diplomatic_proposals (
        LEAST(from_alliance_id, to_alliance_id),
        GREATEST(from_alliance_id, to_alliance_id),
        proposed_status
    ) WHERE status = 'pending';
CREATE INDEX IF NOT EXISTS idx_diplomatic_proposals_to
    ON diplomatic_proposals (to_alliance_id, status);

ALTER TABLE alliance_wars
    ADD COLUMN IF NOT EXISTS ends_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS attacker_destroyed BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS defender_destroyed BIGINT NOT NULL DEFAULT 0;
COMMENT ON COLUMN alliance_wars.attacker_destroyed IS
    'Cost in resources of the units that the attacking alliance destroyed';
COMMENT ON COLUMN alliance_wars.defender_destroyed IS
    'Cost in resources of the units that the defending alliance destroyed';

-- Of several open wars between the same two, the oldest stays.
UPDATE alliance_wars AS war
SET status = 'ended', ended_at = CURRENT_TIMESTAMP, end_reason = 'duplicate'
WHERE war.status <> 'ended' AND (
    war.attacker_alliance_id = war.defender_alliance_id
    OR EXISTS (
        SELECT 1 FROM alliance_wars AS other
        WHERE other.status <> 'ended' AND other.id < war.id
          AND LEAST(other.attacker_alliance_id, other.defender_alliance_id)
              = LEAST(war.attacker_alliance_id, war.defender_alliance_id)
          AND GREATEST(other.attacker_alliance_id, other.defender_alliance_id)
              = GREATEST(war.attacker_alliance_id, war.defender_alliance_id)
    )
);
UPDATE alliance_wars
SET status = 'active',
    started_at = COALESCE(started_at, CURRENT_TIMESTAMP),
    ends_at = now() + INTERVAL '30 days'
WHERE status <> 'ended' OR status IS NULL;
ALTER TABLE alliance_wars
    ALTER COLUMN status SET NOT NULL,
    ADD CONSTRAINT alliance_wars_open_has_end CHECK (status = 'ended' OR ends_at IS NOT NULL);
CREATE UNIQUE INDEX IF NOT EXISTS alliance_wars_one_open
    ON alliance_wars (
        LEAST(attacker_alliance_id, defender_alliance_id),
        GREATEST(attacker_alliance_id, defender_alliance_id)
    ) WHERE status <> 'ended';
CREATE INDEX IF NOT EXISTS idx_alliance_wars_due
    ON alliance_wars (ends_at) WHERE status <> 'ended';

-- A battle counts once for a war.
CREATE UNIQUE INDEX IF NOT EXISTS war_battles_one_report
    ON war_battles (war_id, combat_id) WHERE combat_id IS NOT NULL;
