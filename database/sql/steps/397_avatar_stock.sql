-- Each edition belongs to this catalogue. A NULL cap keeps existing avatars
-- unlimited. An issued copy is never put back by erasure, refund or transfer.
ALTER TABLE cosmetics
    ADD COLUMN IF NOT EXISTS stock_used BIGINT NOT NULL DEFAULT 0 CHECK (stock_used >= 0),
    ADD COLUMN IF NOT EXISTS stock_limit INTEGER;
ALTER TABLE cosmetics DROP CONSTRAINT IF EXISTS avatar_edition_limit;
ALTER TABLE cosmetics ADD CONSTRAINT avatar_edition_limit CHECK (
    stock_limit IS NULL OR
    (kind = 'avatar' AND stock_limit BETWEEN 1 AND 1000000000 AND stock_limit >= stock_used)
);

-- Include surviving ownership and historic purchases no longer held. A live
-- purchase contributes once via its ownership record, not again via its receipt.
UPDATE cosmetics AS c SET stock_used = GREATEST(c.stock_used, issued.total)
FROM (
    SELECT code, count(*) AS total FROM (
        SELECT cosmetic_code AS code FROM player_cosmetics WHERE kind = 'avatar'
        UNION ALL
        SELECT p.item_code FROM premium_purchases p
        WHERE p.item->>'category' = 'cosmetic' AND p.item->>'kind' = 'avatar'
          AND NOT EXISTS (
              SELECT 1 FROM player_cosmetics pc
              WHERE pc.user_id = p.user_id AND pc.cosmetic_code = p.item_code
                AND pc.source = 'purchase' AND pc.reference = p.id::TEXT
          )
    ) copies GROUP BY code
) issued WHERE c.kind = 'avatar' AND c.code = issued.code;

-- AFTER INSERT runs only for successful inserts (including ON CONFLICT DO
-- NOTHING). The conditional UPDATE serializes competing claims on the same
-- edition. A rejected or rolled-back delivery consumes nothing.
CREATE OR REPLACE FUNCTION issue_avatar_copy() RETURNS TRIGGER
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'UPDATE' AND NEW.cosmetic_code = OLD.cosmetic_code THEN
        RETURN NULL;
    END IF;
    UPDATE cosmetics SET stock_used = stock_used + 1
    WHERE code = NEW.cosmetic_code AND (stock_limit IS NULL OR stock_used < stock_limit);
    IF NOT FOUND THEN
        RAISE EXCEPTION 'cosmetic_sold_out' USING ERRCODE = '23514',
            CONSTRAINT = 'avatar_edition_limit';
    END IF;
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS issue_avatar_copy ON player_cosmetics;
CREATE TRIGGER issue_avatar_copy AFTER INSERT OR UPDATE OF cosmetic_code ON player_cosmetics
    FOR EACH ROW WHEN (NEW.kind = 'avatar') EXECUTE FUNCTION issue_avatar_copy();
