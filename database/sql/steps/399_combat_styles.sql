-- A separate ownership slot for each effect. The existing unique index on
-- (user_id, kind) WHERE worn allows these to coexist with skins and themes.
ALTER TABLE cosmetics DROP CONSTRAINT IF EXISTS cosmetics_kind_check;
ALTER TABLE cosmetics ADD CONSTRAINT cosmetics_kind_check CHECK (
    kind IN ('ship_skin','building_skin','theme','decoration','badge','avatar',
             'fleet_beam','defense_beam','dome_shield')
);
ALTER TABLE cosmetics DROP CONSTRAINT IF EXISTS cosmetics_combat_style;
ALTER TABLE cosmetics ADD CONSTRAINT cosmetics_combat_style CHECK (
    kind NOT IN ('fleet_beam','defense_beam','dome_shield')
    OR (style=code AND target IS NULL AND (
        (kind='fleet_beam' AND code IN ('fleet-pink','fleet-green')) OR
        (kind='defense_beam' AND code IN ('defense-pink','defense-green')) OR
        (kind='dome_shield' AND code IN ('dome-pink','dome-green'))
    ))
);

INSERT INTO cosmetics(code,kind,rarity,name,description,style,price,matrix_level,position)
VALUES
    ('fleet-pink','fleet_beam','epic','Bubblegum Barrage',
     'Colors your ships’ beam fire pink.','fleet-pink',850,3,111),
    ('fleet-green','fleet_beam','epic','Lime Lightning',
     'Colors your ships’ beam fire green.','fleet-green',850,3,112),
    ('defense-pink','defense_beam','rare','Raspberry Rampart',
     'Colors your planetary defenses’ beam fire pink.','defense-pink',750,2,113),
    ('defense-green','defense_beam','rare','Emerald Intercept',
     'Colors your planetary defenses’ beam fire green.','defense-green',750,2,114),
    ('dome-pink','dome_shield','epic','Rose Nebula',
     'Adds a pink shimmer to both small and large shield domes.','dome-pink',1200,4,115),
    ('dome-green','dome_shield','epic','Jade Nebula',
     'Adds a green shimmer to both small and large shield domes.','dome-green',1200,4,116)
ON CONFLICT (code) DO NOTHING;
