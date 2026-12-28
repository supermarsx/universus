-- Social only. No diplomacy, combat or targeting rule reads this table.
CREATE TABLE player_relationships (
    id SERIAL PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    other_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    state TEXT NOT NULL DEFAULT 'request' CHECK (state IN ('request', 'friends', 'war')),
    user_public BOOLEAN NOT NULL DEFAULT FALSE,
    other_public BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    cancelled_at TIMESTAMPTZ,
    CHECK (user_id <> other_id)
);
CREATE UNIQUE INDEX player_relationship_pair ON player_relationships
    (LEAST(user_id, other_id), GREATEST(user_id, other_id));
CREATE INDEX player_relationship_from ON player_relationships (user_id, created_at);
CREATE INDEX player_relationship_to ON player_relationships (other_id);

-- Blocking in either direction removes consent. Unblocking cannot restore it.
CREATE FUNCTION break_player_relationship() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM player_relationships WHERE
        (user_id = NEW.user_id AND other_id = NEW.blocked_user_id) OR
        (other_id = NEW.user_id AND user_id = NEW.blocked_user_id);
    RETURN NEW;
END $$;
CREATE TRIGGER break_player_relationship AFTER INSERT OR UPDATE ON player_blocks
    FOR EACH ROW EXECUTE FUNCTION break_player_relationship();

CREATE FUNCTION player_contact_allowed(sender_id integer, recipient_id integer)
RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT NOT EXISTS (SELECT FROM player_blocks b WHERE
        (b.user_id = sender_id AND b.blocked_user_id = recipient_id) OR
        (b.user_id = recipient_id AND b.blocked_user_id = sender_id))
    AND CASE COALESCE((SELECT dm_privacy FROM theme_preferences WHERE user_id = recipient_id), 'everyone')
        WHEN 'everyone' THEN TRUE
        WHEN 'alliance' THEN EXISTS (
            SELECT FROM alliance_members a JOIN alliance_members b USING (alliance_id)
            WHERE a.user_id = sender_id AND b.user_id = recipient_id)
        ELSE FALSE END
$$;
