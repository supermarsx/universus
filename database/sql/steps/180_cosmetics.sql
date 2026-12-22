-- Cosmetics: looks that players own and wear (COS-001 to COS-003). A row says
-- how something looks and nothing about the game, so none can help anybody.

CREATE TABLE IF NOT EXISTS cosmetics (
    code VARCHAR(60) PRIMARY KEY CHECK (code ~ '^[a-z][a-z0-9-]*$'),
    kind TEXT NOT NULL CHECK
        (kind IN ('ship_skin', 'building_skin', 'theme', 'decoration', 'badge', 'avatar')),
    rarity TEXT NOT NULL CHECK (rarity IN ('common', 'rare', 'epic', 'legendary')),
    name VARCHAR(80) NOT NULL CHECK (btrim(name) <> ''),
    description VARCHAR(300) NOT NULL DEFAULT '',
    -- Which look of the site's own style sheet it is.
    style VARCHAR(60) NOT NULL CHECK (style ~ '^[a-z][a-z0-9-]*$'),
    -- The ship or building that it is for. NULL: all of its kind.
    target VARCHAR(40) CHECK (target ~ '^[a-zA-Z]+$'),
    -- In Dark Matter. NULL: it is not sold, only won.
    price INTEGER CHECK (price > 0),
    -- The Matrix level that a buyer needs.
    matrix_level INTEGER CHECK (matrix_level BETWEEN 1 AND 10),
    position INTEGER NOT NULL DEFAULT 0,
    -- FALSE takes it off the shelf. Whoever has it keeps it.
    active BOOLEAN NOT NULL DEFAULT TRUE,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (code, kind)
);

INSERT INTO cosmetics
    (code, kind, rarity, name, description, style, target, price, matrix_level, position)
VALUES
    ('comet-avatar', 'avatar', 'common', 'Comet', 'A comet as your picture.',
     'comet-avatar', NULL, 300, NULL, 10),
    ('matrix-badge', 'badge', 'legendary', 'Matrix Awakened Badge', 'A badge in glowing green.',
     'matrix-badge', NULL, 500, NULL, 20),
    ('neon-fleet-trail', 'ship_skin', 'rare', 'Neon Fleet Trail', 'Your ships leave a trail of light.',
     'neon-fleet-trail', NULL, 800, NULL, 30),
    ('matrix-cruiser', 'ship_skin', 'epic', 'Matrix Sentinel Cruiser', 'Digital rain runs over the hull.',
     'matrix-cruiser', 'cruiser', 1500, NULL, 31),
    ('matrix-battleship', 'ship_skin', 'legendary', 'Matrix Digital Battleship',
     'Streams of code on dark armour.', 'matrix-battleship', 'battleship', 2500, 5, 32),
    ('solar-foundry', 'building_skin', 'rare', 'Solar Foundry', 'Mines with a golden glow.',
     'solar-foundry', NULL, 800, NULL, 40),
    ('matrix-decoration', 'decoration', 'rare', 'Digital Rain Monument',
     'A monument of falling code on your planet.', 'matrix-decoration', NULL, 1000, NULL, 50),
    ('matrix-complete', 'theme', 'legendary', 'Complete Matrix Theme',
     'Green light on black for the whole command centre.', 'matrix-complete', NULL, 3000, NULL, 60),
    -- Only on the Matrix track (step 182).
    ('signal-badge', 'badge', 'common', 'First Signal', 'You heard the signal.',
     'signal-badge', NULL, NULL, NULL, 100),
    ('signal-avatar', 'avatar', 'common', 'Operator', 'The picture of an operator.',
     'signal-avatar', NULL, NULL, NULL, 101),
    ('signal-beacon', 'decoration', 'rare', 'Signal Beacon', 'A beacon that answers the signal.',
     'signal-beacon', NULL, NULL, NULL, 102),
    ('signal-hull', 'ship_skin', 'rare', 'Signal Hull', 'Lines of light on every ship.',
     'signal-hull', NULL, NULL, NULL, 103),
    ('signal-facade', 'building_skin', 'epic', 'Signal Facade', 'Lines of light on every building.',
     'signal-facade', NULL, NULL, NULL, 104),
    ('architect-avatar', 'avatar', 'epic', 'Architect', 'The picture of the architect.',
     'architect-avatar', NULL, NULL, NULL, 105),
    ('architect-theme', 'theme', 'legendary', 'Architect Theme', 'The end of the track, in white and green.',
     'architect-theme', NULL, NULL, NULL, 106)
ON CONFLICT DO NOTHING;

CREATE TABLE IF NOT EXISTS player_cosmetics (
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    cosmetic_code VARCHAR(60) NOT NULL,
    kind TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('purchase', 'promotion', 'matrix', 'earlier')),
    -- The purchase, the use of a code or the level. By it a refund finds what
    -- it has to take back.
    reference VARCHAR(100) NOT NULL DEFAULT '',
    worn BOOLEAN NOT NULL DEFAULT FALSE,
    obtained_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, cosmetic_code),
    FOREIGN KEY (cosmetic_code, kind) REFERENCES cosmetics (code, kind)
);
CREATE UNIQUE INDEX IF NOT EXISTS player_cosmetics_one_worn
    ON player_cosmetics (user_id, kind) WHERE worn;

-- What players own from the tables of step 10, which nothing uses any more.
INSERT INTO player_cosmetics (user_id, cosmetic_code, kind, source, obtained_at)
SELECT owned.user_id, cosmetics.code, cosmetics.kind, 'earlier', COALESCE(owned.purchased_at, now())
FROM user_cosmetics AS owned
JOIN shop_cosmetic_items AS item ON item.id = owned.cosmetic_item_id
JOIN cosmetics ON cosmetics.code = replace(item.item_code, '_', '-')
ON CONFLICT DO NOTHING;
