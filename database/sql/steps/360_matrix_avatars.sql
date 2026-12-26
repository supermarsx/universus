-- Permanent player portraits. The shop charges Dark Matter, and wearing one
-- replaces only the current avatar. Preserve existing ownership and admin edits.
INSERT INTO cosmetics (code, kind, rarity, name, description, style, price, position)
SELECT code, 'avatar', rarity, title, 'Wear the ' || title || ' portrait as your player picture.',
       code, price, sort_order
FROM (VALUES
    ('redditor-avatar',  'common',    'Redditor',    300, 70),
    ('doomer-avatar',    'common',    'Doomer',      300, 71),
    ('veteran-avatar',   'rare',      'Veteran',     500, 72),
    ('starfan-avatar',   'rare',      'Star Fan',    500, 73),
    ('matrixfan-avatar', 'rare',      'Matrix Fan',  500, 74),
    ('fortress-avatar',  'epic',      'Fortress',    800, 75),
    ('fedora-avatar',    'common',    'Fedora',      300, 76),
    ('troll-avatar',     'rare',      'Troll',       500, 77),
    ('memester-avatar',  'common',    'Memester',    300, 78),
    ('catpilot-avatar',  'epic',      'Cat Pilot',   800, 79),
    ('voidwhale-avatar', 'legendary', 'Void Whale', 1200, 80),
    ('solaris-avatar',   'legendary', 'Solaris',    1200, 81),
    ('archivist-avatar', 'epic',      'Archivist',   800, 82),
    ('spore-avatar',     'epic',      'Spore',       800, 83),
    ('eclipse-avatar',   'legendary', 'Eclipse',    1200, 84)
) AS portraits(code, rarity, title, price, sort_order)
ON CONFLICT (code) DO NOTHING;
