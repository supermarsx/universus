-- Ordered route identifiers only. A hidden route may also have a place in
-- the order, so restoring visibility need not discard its position.
CREATE FUNCTION valid_sidebar_items(items jsonb) RETURNS boolean
LANGUAGE plpgsql IMMUTABLE STRICT AS $$
DECLARE paths jsonb;
BEGIN
    IF jsonb_typeof(items)<>'object' OR NOT (items ?& ARRAY['hidden','order'])
       OR items - ARRAY['hidden','order'] <> '{}' THEN RETURN false; END IF;
    FOREACH paths IN ARRAY ARRAY[items->'hidden',items->'order'] LOOP
        IF jsonb_typeof(paths)<>'array' THEN RETURN false; END IF;
        IF jsonb_array_length(paths)>100 THEN RETURN false; END IF;
        IF EXISTS (SELECT FROM jsonb_array_elements_text(paths) AS p(path)
                   WHERE path IS NULL OR length(path)>128
                      OR path COLLATE "C" !~ '^(/[a-z0-9][a-z0-9_-]*)+$')
           OR jsonb_array_length(paths)<>(SELECT count(DISTINCT value) FROM jsonb_array_elements(paths))
        THEN RETURN false; END IF;
    END LOOP;
    RETURN NOT ((items->'hidden') ?| ARRAY['/account/settings','/account/appearance']);
END $$;

ALTER TABLE theme_preferences ADD COLUMN IF NOT EXISTS sidebar_items jsonb NOT NULL
    DEFAULT '{"hidden":[],"order":[]}' CHECK (valid_sidebar_items(sidebar_items));
