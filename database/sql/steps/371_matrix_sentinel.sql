-- The Sentinel joins the early Matrix tiers. Existing ownership, equipped
-- looks and operator-defined level requirements remain untouched.
UPDATE cosmetics
SET matrix_level = 3, updated_at = now()
WHERE code = 'matrix-cruiser' AND matrix_level IS NULL;
