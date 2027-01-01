-- Separate opt-ins. Existing economies keep their original rules.
INSERT INTO config_parameters(category_id,parameter_key,parameter_name,description,
                              data_type,current_value,default_value,is_public,is_editable)
SELECT c.category_id, setting.key, setting.name, setting.help, 'boolean','false','false',FALSE,TRUE
FROM config_categories c CROSS JOIN (VALUES
 ('gameplay.player_classes','Player classes','Allow one specialization per commander. Turning this off suspends all class bonuses without erasing choices.'),
 ('gameplay.alliance_classes','Alliance classes','Allow founders to select one permanent specialization for their alliance. Bonuses follow membership.'),
 ('gameplay.auctioneer','Auctioneer','Open hourly metal auctions for one hour of faster research. All bids are spent. Existing prizes remain valid.')
) AS setting(key,name,help)
WHERE c.category_name='gameplay' ON CONFLICT(parameter_key) DO NOTHING;

ALTER TABLE users ADD COLUMN IF NOT EXISTS commander_class TEXT
    CHECK (commander_class IN ('collector','general','discoverer'));
ALTER TABLE alliances ADD COLUMN IF NOT EXISTS alliance_class TEXT
    CHECK (alliance_class IN ('trader','warrior','researcher'));

CREATE OR REPLACE FUNCTION optional_rule(world BIGINT, setting TEXT)
RETURNS boolean LANGUAGE sql STABLE AS $$
 SELECT COALESCE((SELECT game_settings->>setting FROM universes WHERE id=world),
    (SELECT current_value FROM config_parameters WHERE parameter_key=setting AND retired_at IS NULL),'false')='true'
$$;

CREATE OR REPLACE FUNCTION active_player_class(player INTEGER)
RETURNS text LANGUAGE sql STABLE AS $$
 SELECT CASE WHEN commander_class IS NOT NULL AND optional_rule(universe_id,'gameplay.player_classes')
    THEN commander_class ELSE '' END FROM users WHERE id=player
$$;

ALTER TABLE gameplay_modifiers DROP CONSTRAINT IF EXISTS gameplay_modifiers_effect_valid;
ALTER TABLE gameplay_modifiers ADD CONSTRAINT gameplay_modifiers_effect_valid CHECK (effect IN (
    'metal','crystal','deuterium','energy','building_time','research_time','unit_time','crawler'));

-- Keep real intervals. A later selection or disabling a rule must never
-- change the rate used for earlier, uncollected production.
CREATE OR REPLACE FUNCTION refresh_class_effects(player INTEGER) RETURNS void LANGUAGE plpgsql AS $$
DECLARE
    personal TEXT;
    team TEXT;
    changed TIMESTAMPTZ;
BEGIN
    SELECT active_player_class(u.id),
           CASE WHEN a.alliance_class IS NOT NULL AND optional_rule(u.universe_id,'gameplay.alliance_classes')
                THEN a.alliance_class ELSE '' END
      INTO personal, team FROM users u LEFT JOIN alliances a ON a.id=u.alliance_id
      WHERE u.id=player FOR UPDATE OF u;
    IF NOT FOUND THEN RETURN; END IF;
    changed := clock_timestamp();
    UPDATE gameplay_modifiers SET ends_at=GREATEST(starts_at,changed)
      WHERE user_id=player AND ends_at IS NULL AND source IN ('class:player','class:alliance');
    INSERT INTO gameplay_modifiers(user_id,source,effect,bonus_percent,starts_at)
    SELECT player, CASE WHEN kind=personal THEN 'class:player' ELSE 'class:alliance' END,
           effect, amount, changed
      FROM (VALUES ('collector','metal',25),('collector','crystal',25),
        ('collector','deuterium',25),('collector','energy',10),('collector','crawler',50),
        ('discoverer','research_time',25),('general','unit_time',15),
        ('trader','metal',5),('trader','crystal',5),('trader','deuterium',5),
        ('warrior','unit_time',10),('researcher','research_time',10)) AS rates(kind,effect,amount)
      WHERE kind=personal OR kind=team;
END;
$$;

CREATE OR REPLACE FUNCTION class_effects_changed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_TABLE_NAME='users' THEN
        PERFORM refresh_class_effects(NEW.id);
    ELSIF TG_TABLE_NAME='alliances' THEN
        PERFORM refresh_class_effects(id) FROM users WHERE alliance_id=NEW.id ORDER BY id;
    ELSIF TG_TABLE_NAME='universes' THEN
        PERFORM refresh_class_effects(id) FROM users WHERE universe_id=NEW.id
            AND (commander_class IS NOT NULL OR alliance_id IS NOT NULL) ORDER BY id;
    ELSE
        PERFORM refresh_class_effects(id) FROM users WHERE commander_class IS NOT NULL OR alliance_id IS NOT NULL ORDER BY id;
    END IF;
    RETURN NULL;
END;
$$;

DROP TRIGGER IF EXISTS class_changes ON users;
CREATE TRIGGER class_changes AFTER UPDATE OF commander_class,alliance_id,universe_id ON users
FOR EACH ROW WHEN (OLD.commander_class IS DISTINCT FROM NEW.commander_class
    OR OLD.alliance_id IS DISTINCT FROM NEW.alliance_id OR OLD.universe_id IS DISTINCT FROM NEW.universe_id)
EXECUTE FUNCTION class_effects_changed();
DROP TRIGGER IF EXISTS class_changes ON alliances;
CREATE TRIGGER class_changes AFTER UPDATE OF alliance_class ON alliances
FOR EACH ROW WHEN (OLD.alliance_class IS DISTINCT FROM NEW.alliance_class)
EXECUTE FUNCTION class_effects_changed();
DROP TRIGGER IF EXISTS class_changes ON universes;
CREATE TRIGGER class_changes AFTER UPDATE OF game_settings ON universes
FOR EACH ROW WHEN (OLD.game_settings->>'gameplay.player_classes' IS DISTINCT FROM NEW.game_settings->>'gameplay.player_classes'
    OR OLD.game_settings->>'gameplay.alliance_classes' IS DISTINCT FROM NEW.game_settings->>'gameplay.alliance_classes')
EXECUTE FUNCTION class_effects_changed();
DROP TRIGGER IF EXISTS class_changes ON config_parameters;
CREATE TRIGGER class_changes AFTER UPDATE ON config_parameters
FOR EACH ROW WHEN (NEW.parameter_key IN ('gameplay.player_classes','gameplay.alliance_classes')
    AND OLD.current_value IS DISTINCT FROM NEW.current_value)
EXECUTE FUNCTION class_effects_changed();

-- The winning bid is a scheduled research modifier. Outbids can only
-- replace a future prize, never an active or expired bonus.
CREATE INDEX IF NOT EXISTS idx_auction_prizes ON gameplay_modifiers(starts_at,source text_pattern_ops)
    WHERE source LIKE 'auction:%';
