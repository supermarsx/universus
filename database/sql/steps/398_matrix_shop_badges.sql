-- This requirement applies at checkout only. Preserve custom gates and all
-- existing entitlements, including purchases from before Matrix progression.
UPDATE cosmetics SET matrix_level = 3, updated_at = now()
 WHERE code = 'matrix-badge' AND matrix_level IS NULL;

INSERT INTO cosmetics (code,kind,rarity,name,description,style,price,matrix_level,position)
VALUES
    ('cargo-cult-badge','badge','common','Cargo Cult',
     'The freighters will return. Keep the landing lights on.','cargo-cult-badge',250,1,21),
    ('moon-cheese-badge','badge','rare','Moon Cheese',
     'A small bite for a pilot, a giant wedge for the crew.','moon-cheese-badge',400,2,22),
    ('space-pirate-badge','badge','epic','Space Pirate',
     'The eye patch is optional. The loot is not.','space-pirate-badge',900,4,23),
    ('galaxy-brain-badge','badge','epic','Galaxy Brain',
     'Already planning the next three universes.','galaxy-brain-badge',1800,6,24),
    ('im-rich-badge','badge','legendary','I''m Rich',
     'All this Dark Matter and I bought a badge.','im-rich-badge',25000,10,25)
ON CONFLICT (code) DO NOTHING;

-- The same mapping applies to profile awards and the staff grant boundary.
CREATE OR REPLACE FUNCTION matrix_shop_badge(item TEXT) RETURNS BOOLEAN
LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE AS $$
    SELECT item IN ('matrix-badge','cargo-cult-badge','moon-cheese-badge',
                    'space-pirate-badge','galaxy-brain-badge','im-rich-badge')
$$;

INSERT INTO badges (code,name,description)
SELECT code,name,description FROM cosmetics
 WHERE kind='badge' AND matrix_shop_badge(code)
 ORDER BY position,code
ON CONFLICT (code) DO NOTHING;

-- Only remove a badge that this ownership created. An independent award
-- takes precedence, including the player's existing display slot.
ALTER TABLE user_badges ADD COLUMN IF NOT EXISTS from_cosmetic BOOLEAN NOT NULL DEFAULT FALSE;

CREATE OR REPLACE FUNCTION sync_matrix_shop_badge() RETURNS TRIGGER
LANGUAGE plpgsql SET search_path = public, pg_temp AS $$
BEGIN
    IF TG_OP = 'UPDATE' AND NEW.user_id = OLD.user_id AND NEW.cosmetic_code = OLD.cosmetic_code THEN
        RETURN NULL;
    END IF;
    IF TG_OP <> 'INSERT' AND OLD.kind = 'badge' THEN
        DELETE FROM user_badges u USING badges b
         WHERE u.user_id = OLD.user_id AND u.from_cosmetic
           AND u.badge_id = b.id AND b.code = OLD.cosmetic_code;
    END IF;
    IF TG_OP <> 'DELETE' AND NEW.kind = 'badge' THEN
        INSERT INTO user_badges(user_id,badge_id,earned_at,from_cosmetic)
        SELECT NEW.user_id,b.id,NEW.obtained_at,TRUE FROM badges b
         WHERE b.code = NEW.cosmetic_code AND matrix_shop_badge(b.code)
        ON CONFLICT (user_id,badge_id) DO NOTHING;
    END IF;
    RETURN NULL;
END $$;

DROP TRIGGER IF EXISTS sync_matrix_shop_badge ON player_cosmetics;
CREATE TRIGGER sync_matrix_shop_badge AFTER INSERT OR DELETE OR UPDATE OF user_id,cosmetic_code
ON player_cosmetics FOR EACH ROW EXECUTE FUNCTION sync_matrix_shop_badge();

INSERT INTO user_badges(user_id,badge_id,earned_at,from_cosmetic)
SELECT p.user_id,b.id,p.obtained_at,TRUE
  FROM player_cosmetics p JOIN badges b ON b.code=p.cosmetic_code
 WHERE p.kind='badge' AND matrix_shop_badge(b.code)
ON CONFLICT (user_id,badge_id) DO NOTHING;
