-- Only change inherited stock limits. Keep explicit universe overrides,
-- including zero (unlimited), and leave lifetime sales untouched.
UPDATE config_parameters AS p
SET default_value = tier.new_cap,
    current_value = CASE
      WHEN p.current_value = tier.old_cap
        AND NOT COALESCE((
            SELECT h.change_kind = 'set' AND h.new_value = p.current_value
            FROM config_change_history AS h
            WHERE h.parameter_id = p.parameter_id AND NOT COALESCE(h.is_rolled_back, FALSE)
            ORDER BY h.change_id DESC LIMIT 1
        ), FALSE)
      THEN tier.new_cap ELSE p.current_value END
FROM (VALUES ('flex_shop.rare', '1000', '250'),
             ('flex_shop.epic', '100', '75'),
             ('flex_shop.legendary', '10', '5')) AS tier(key, old_cap, new_cap)
WHERE p.parameter_key = tier.key AND p.default_value = tier.old_cap;
