-- The fleet and combat code reads these effects now, so they can be sold.
UPDATE premium_items SET active = TRUE, updated_at = now()
WHERE code IN ('booster-fleet-speed', 'booster-protection', 'officer-admiral', 'officer-engineer');
