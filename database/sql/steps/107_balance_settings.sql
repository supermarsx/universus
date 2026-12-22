-- Migration 107: complete the balance settings and state their rules
--
-- Values an operator has already changed are kept.

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, validation_rules)
SELECT category.category_id, setting.key, setting.name, setting.description, 'number',
       setting.value, setting.value, setting.min_value, setting.max_value,
       CASE WHEN setting.whole THEN '{"integer": true}'::jsonb END
FROM (VALUES
    ('combat', 'combat.loot_percentage', 'Loot Percentage',
     'Share of each resource on the planet that a winning attacker can take',
     '0.5', 0, 1, FALSE),
    ('defense', 'defense.rebuild_chance', 'Defense Rebuild Chance',
     'Chance that a destroyed defense is rebuilt free after a battle',
     '0.7', 0, 1, FALSE),
    ('ships', 'fleet.ship_speed_multiplier', 'Ship Speed Multiplier',
     'Multiplies the speed of every ship; flight time falls with its square root',
     '1', 0.1, 100, FALSE),
    ('ships', 'fleet.min_destroy_flight_seconds', 'Shortest Moon Destruction Flight',
     'Minimum one-way flight time in seconds of a moon destruction mission',
     '1800', 1, 604800, TRUE),
    ('ships', 'ships.max_units_per_order', 'Units per Order',
     'Largest number of ships or defenses in one order',
     '100000', 1, 1000000, TRUE),
    ('ships', 'ships.max_waiting_orders', 'Waiting Unit Orders',
     'Largest number of waiting ship and defense orders on one planet or moon',
     '10', 1, 100, TRUE),
    ('universe', 'moon.chance_unit', 'Debris per Percent of Moon Chance',
     'Metal and crystal in a debris field that give one percent of moon chance',
     '100000', 1000, 1000000000, TRUE),
    ('universe', 'moon.chance_cap_percent', 'Highest Moon Chance',
     'Upper limit of the moon chance in percent',
     '20', 0, 100, TRUE),
    ('universe', 'moon.base_diameter', 'Moon Base Diameter',
     'Moon diameter in km before the chance is added',
     '2000', 1, 100000, TRUE),
    ('universe', 'moon.diameter_per_percent', 'Moon Diameter per Percent',
     'Diameter in km added for each percent of moon chance',
     '250', 0, 10000, TRUE),
    ('universe', 'moon.diameter_jitter', 'Moon Diameter Variation',
     'Random variation of the diameter in km, up or down',
     '200', 0, 5000, TRUE),
    ('universe', 'moon.min_diameter', 'Smallest Moon Diameter',
     'Lower limit of the diameter in km',
     '2000', 1, 100000, TRUE),
    ('universe', 'moon.max_diameter', 'Largest Moon Diameter',
     'Upper limit of the diameter in km',
     '12000', 1, 100000, TRUE),
    ('universe', 'moon.base_fields', 'Moon Base Fields',
     'Building fields of a moon without a lunar base',
     '1', 1, 1000, TRUE),
    ('universe', 'moon.fields_per_lunar_base', 'Fields per Lunar Base Level',
     'Fields added by each lunar base level, before the one it uses',
     '3', 1, 100, TRUE),
    ('universe', 'moon.max_lunar_base', 'Highest Lunar Base Level',
     'Highest level of the lunar base',
     '10', 1, 100, TRUE),
    ('universe', 'moon.scan_cost_deuterium', 'Phalanx Scan Cost',
     'Deuterium used by one sensor phalanx scan',
     '5000', 0, 1000000000, TRUE),
    ('universe', 'moon.scan_cooldown_seconds', 'Phalanx Scan Cooldown',
     'Seconds between two scans from one moon',
     '3', 0, 86400, TRUE),
    ('universe', 'moon.jump_gate_cooldown_seconds', 'Jump Gate Cooldown',
     'Seconds before a jump gate can be used again',
     '3600', 0, 604800, TRUE),
    ('universe', 'moon.destroy_factor', 'Moon Destruction Factor',
     'Scales the chance to destroy a moon',
     '1', 0, 100, FALSE),
    ('universe', 'moon.deathstar_loss_factor', 'Deathstar Loss Factor',
     'Scales the chance to lose deathstars when the attempt fails',
     '1', 0, 100, FALSE)
) AS setting (category, key, name, description, value, min_value, max_value, whole)
JOIN config_categories AS category ON category.category_name = setting.category
ON CONFLICT (parameter_key) DO NOTHING;

-- Counts and amounts are whole numbers. Until now nothing said so.
UPDATE config_parameters
SET validation_rules = COALESCE(validation_rules, '{}'::jsonb) || '{"integer": true}'::jsonb
WHERE parameter_key IN (
    'combat.max_battle_rounds', 'combat.noob_protection_points',
    'resources.starting_metal', 'resources.starting_crystal', 'resources.starting_deuterium',
    'buildings.max_queue_size', 'fleet.max_active_per_planet',
    'universe.max_galaxies', 'universe.max_systems', 'universe.max_planets',
    'universe.player_starting_planets', 'alliance.max_members', 'alliance.creation_cost',
    'gameplay.auth_rate_limit_window_seconds', 'gameplay.auth_rate_limit_max_attempts',
    'gameplay.auth_captcha_failure_threshold', 'notifications.smtp_port'
);
UPDATE config_parameters SET min_value = 1, max_value = 65535
WHERE parameter_key = 'notifications.smtp_port' AND min_value IS NULL AND max_value IS NULL;

-- These two scale unit strength, like combat.damage_multiplier. Their old names
-- described percentages and their limit of 1 allowed only weaker units.
UPDATE config_parameters
SET parameter_name = 'Shield Strength Multiplier',
    description = 'Multiplies the shield of every unit in combat', max_value = 10
WHERE parameter_key = 'combat.shield_absorption';
UPDATE config_parameters
SET parameter_name = 'Hull Strength Multiplier',
    description = 'Multiplies the hull of every unit in combat', min_value = 0.1, max_value = 10
WHERE parameter_key = 'combat.armor_reduction';

-- The shipped templates escaped their quotes twice, which is not valid JSON.
UPDATE config_parameters
SET current_value = CASE
        WHEN current_value = default_value THEN replace(current_value, '\\"', '\"')
        ELSE current_value
    END,
    default_value = replace(default_value, '\\"', '\"')
WHERE parameter_key = 'notifications.templates';

-- Services read settings when they use them, so no change needs a restart.
UPDATE config_parameters SET requires_restart = FALSE WHERE requires_restart;

UPDATE config_parameters SET is_public = TRUE
WHERE split_part(parameter_key, '.', 1) IN
        ('combat', 'defense', 'resources', 'buildings', 'research', 'fleet', 'ships',
         'moon', 'universe', 'alliance')
   OR parameter_key IN ('gameplay.speed', 'gameplay.difficulty_factor', 'gameplay.server_name');

DO $$
DECLARE
    missing TEXT;
BEGIN
    SELECT string_agg(required.key, ', ' ORDER BY required.key) INTO missing
    FROM (VALUES
        ('combat.loot_percentage'),
        ('defense.rebuild_chance'),
        ('fleet.ship_speed_multiplier'),
        ('fleet.min_destroy_flight_seconds'),
        ('ships.max_units_per_order'),
        ('ships.max_waiting_orders'),
        ('moon.chance_unit'),
        ('moon.chance_cap_percent'),
        ('moon.base_diameter'),
        ('moon.diameter_per_percent'),
        ('moon.diameter_jitter'),
        ('moon.min_diameter'),
        ('moon.max_diameter'),
        ('moon.base_fields'),
        ('moon.fields_per_lunar_base'),
        ('moon.max_lunar_base'),
        ('moon.scan_cost_deuterium'),
        ('moon.scan_cooldown_seconds'),
        ('moon.jump_gate_cooldown_seconds'),
        ('moon.destroy_factor'),
        ('moon.deathstar_loss_factor')
    ) AS required(key)
    WHERE NOT EXISTS (
        SELECT 1 FROM config_parameters WHERE parameter_key = required.key
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'setting categories are incomplete; missing keys: %', missing;
    END IF;
END $$;
