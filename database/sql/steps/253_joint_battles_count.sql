-- A battle counts for everyone who fought on the side that won, not only for the
-- two players named in the report (step 161), and once for each of them however
-- many fleets they had in it: the event is named after the battle.
CREATE OR REPLACE FUNCTION note_joint_battle() RETURNS TRIGGER LANGUAGE plpgsql AS $$
DECLARE
    winning_side TEXT;
BEGIN
    SELECT winner INTO winning_side FROM combat_reports
    WHERE id = NEW.report_id AND attacker_id IS DISTINCT FROM defender_id;
    IF winning_side IS DISTINCT FROM NEW.side THEN
        RETURN NULL;
    END IF;
    PERFORM note_game_event(NEW.user_id, 'battles_won', 'battle:' || NEW.report_id);
    IF NEW.side = 'defender' THEN
        PERFORM note_game_event(NEW.user_id, 'defences_won', 'battle:' || NEW.report_id);
    END IF;
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS game_event_joint_battle ON combat_report_participants;
CREATE TRIGGER game_event_joint_battle AFTER INSERT ON combat_report_participants
    FOR EACH ROW EXECUTE FUNCTION note_joint_battle();

