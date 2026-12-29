-- Player moves are opt-in. The cost and limits can be inherited or pinned
-- independently in each universe.
INSERT INTO config_categories (category_name, display_name, description, sort_order)
VALUES ('planets', 'Planets', 'Player planet relocation rules.', 66)
ON CONFLICT (category_name) DO NOTHING;

INSERT INTO config_parameters
    (category_id,parameter_key,parameter_name,description,data_type,current_value,
     default_value,min_value,max_value,validation_rules,is_public,is_editable)
SELECT category_id, key, label, help, kind, initial, initial, minimum, maximum,
       CASE WHEN kind='number' THEN '{"integer":true}'::jsonb END, FALSE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('planets.relocation_enabled', 'Allow planet relocation',
     'Allow players to move their planets to vacant positions.', 'boolean', 'false', NULL, NULL),
    ('planets.relocation_cost', 'Relocation cost',
     'Dark Matter charged for each move. Zero makes moves free.', 'number', '0', 0, 1000000),
    ('planets.relocation_hours', 'Relocation window',
     'Hours from account creation in which moves are allowed. Zero removes the time limit.', 'number', '48', 0, 87600),
    ('planets.relocation_limit', 'Moves per account',
     'Total moves across all planets of one account. Zero allows unlimited moves.', 'number', '1', 0, 1000000),
    ('planets.relocation_cooldown_hours', 'Relocation cooldown',
     'Hours between moves on the same account. Zero removes the wait.', 'number', '0', 0, 87600)
) AS settings(key,label,help,kind,initial,minimum,maximum)
WHERE category_name='planets' ON CONFLICT (parameter_key) DO NOTHING;

-- Keep account-wide limits intact after abandoning a colony. planet_id is
-- historical and deliberately has no foreign key to a live planet.
CREATE TABLE planet_relocations (
    id BIGSERIAL PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    planet_id INTEGER NOT NULL,
    old_galaxy INTEGER NOT NULL,
    old_system INTEGER NOT NULL,
    old_position INTEGER NOT NULL,
    galaxy INTEGER NOT NULL,
    system INTEGER NOT NULL,
    position INTEGER NOT NULL,
    cost INTEGER NOT NULL CHECK (cost BETWEEN 0 AND 1000000),
    moved_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX planet_relocations_by_account ON planet_relocations(user_id, moved_at DESC);
