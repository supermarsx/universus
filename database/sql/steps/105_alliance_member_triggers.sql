-- Migration 105: make alliance_members writable
--
-- update_alliance_stats summed users.score, a column that does not exist, so
-- every write to alliance_members failed. Scores are in player_scores.
-- Triggers and their names stay as step 11 made them.

CREATE OR REPLACE FUNCTION update_alliance_stats(p_alliance_id INTEGER)
RETURNS VOID AS $$
BEGIN
    UPDATE alliances
    SET total_members = (
            SELECT COUNT(*) FROM alliance_members
            WHERE alliance_id = p_alliance_id
        ),
        total_score = (
            SELECT COALESCE(SUM(score.total_score), 0)
            FROM alliance_members AS member
            JOIN player_scores AS score ON score.user_id = member.user_id
            WHERE member.alliance_id = p_alliance_id
        ),
        total_planets = (
            SELECT COUNT(*)
            FROM planets AS planet
            JOIN alliance_members AS member ON member.user_id = planet.user_id
            WHERE member.alliance_id = p_alliance_id
        ),
        updated_at = CURRENT_TIMESTAMP
    WHERE id = p_alliance_id;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION trigger_update_alliance_stats()
RETURNS TRIGGER AS $$
BEGIN
    IF TG_OP <> 'DELETE' THEN
        PERFORM update_alliance_stats(NEW.alliance_id);
    END IF;
    IF TG_OP = 'DELETE'
       OR (TG_OP = 'UPDATE' AND OLD.alliance_id <> NEW.alliance_id) THEN
        PERFORM update_alliance_stats(OLD.alliance_id);
    END IF;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

-- A member row also goes when its alliance or its user is deleted. The history
-- must then not refer to the row that is gone.
CREATE OR REPLACE FUNCTION trigger_log_alliance_history()
RETURNS TRIGGER AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        INSERT INTO alliance_history (alliance_id, event_type, description, related_user_id)
        VALUES (NEW.alliance_id, 'member_joined',
                'New member joined the alliance', NEW.user_id);
    ELSIF TG_OP = 'UPDATE' AND NEW.rank <> OLD.rank THEN
        INSERT INTO alliance_history (alliance_id, event_type, description, related_user_id)
        VALUES (NEW.alliance_id, 'rank_changed',
                'Member rank changed from ' || OLD.rank || ' to ' || NEW.rank, NEW.user_id);
    ELSIF TG_OP = 'DELETE' THEN
        INSERT INTO alliance_history (alliance_id, event_type, description, related_user_id)
        SELECT alliance.id, 'member_left', 'Member left the alliance',
               (SELECT id FROM users WHERE id = OLD.user_id)
        FROM alliances AS alliance
        WHERE alliance.id = OLD.alliance_id;
    END IF;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
