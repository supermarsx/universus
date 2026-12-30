INSERT INTO config_parameters
    (category_id,parameter_key,parameter_name,description,data_type,current_value,
     default_value,is_public,is_editable)
SELECT category_id,'vacation.enabled','Allow vacation mode',
       'Turning this off cancels scheduled and delayed starts. Active vacations and automatic returns continue.',
       'boolean','true','true',true,true
FROM config_categories WHERE category_name='vacation'
ON CONFLICT (parameter_key) DO NOTHING;

-- Clear future and delayed starts in the same commit as the policy change.
-- No subsequent worker tick (or player login) is required before re-enabling.
CREATE OR REPLACE FUNCTION cancel_disabled_vacation_starts()
RETURNS trigger LANGUAGE plpgsql SET search_path=public,pg_temp AS $$
DECLARE
    scope_id bigint;
BEGIN
    IF TG_TABLE_NAME='universes' THEN
        scope_id := NEW.id;
    END IF;
    UPDATE users p SET vacation_scheduled_start_at=NULL, vacation_scheduled_end_at=NULL,
        vacation_schedule_blocked=false, vacation_schedule_retry_at=NULL, vacation_pending_until=NULL
    FROM universes u CROSS JOIN config_parameters c
    WHERE p.universe_id=u.id AND (scope_id IS NULL OR u.id=scope_id)
      AND c.parameter_key='vacation.enabled'
      AND COALESCE(u.game_settings->>c.parameter_key,c.current_value)='false'
      AND NOT p.vacation_mode AND p.vacation_scheduled_start_at IS NOT NULL;
    RETURN NULL;
END;
$$;

DROP TRIGGER IF EXISTS vacation_global_policy ON config_parameters;
CREATE TRIGGER vacation_global_policy AFTER UPDATE OF current_value ON config_parameters
FOR EACH ROW WHEN (NEW.parameter_key='vacation.enabled' AND NEW.current_value='false'
    AND OLD.current_value IS DISTINCT FROM NEW.current_value)
EXECUTE FUNCTION cancel_disabled_vacation_starts();

DROP TRIGGER IF EXISTS vacation_world_policy ON universes;
CREATE TRIGGER vacation_world_policy AFTER UPDATE OF game_settings ON universes
FOR EACH ROW WHEN ((OLD.game_settings->>'vacation.enabled') IS DISTINCT FROM (NEW.game_settings->>'vacation.enabled'))
EXECUTE FUNCTION cancel_disabled_vacation_starts();
