-- One purchase owns the family. The light variant is a display choice on
-- that exact entitlement, so removing ownership also removes the choice.
ALTER TABLE player_cosmetics
    ADD COLUMN IF NOT EXISTS light_variant BOOLEAN NOT NULL DEFAULT FALSE
    CHECK (NOT light_variant OR kind = 'theme');

INSERT INTO cosmetics (code, kind, rarity, name, description, style, price, position)
SELECT code, 'theme', 'legendary', title, 'Includes both dark and light versions.',
       code, 3000, sort_order
FROM (VALUES
    ('spring-dark',      'Spring',      61),
    ('summer-dark',      'Summer',      62),
    ('autumn-dark',      'Autumn',      63),
    ('winter-dark',      'Winter',      64),
    ('oled-dark',        'OLED',        65),
    ('terminal-dark',    'Terminal',    66),
    ('underground-dark', 'Underground', 67),
    ('heroes-dark',      'Heroes',      68),
    ('pop-dark',         'Pop',         69)
) AS families(code, title, sort_order)
ON CONFLICT (code) DO NOTHING;
