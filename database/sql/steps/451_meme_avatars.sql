INSERT INTO cosmetics (code,kind,rarity,name,description,style,price,position)
VALUES
 ('space-mate-avatar','avatar','rare','Space Mate','A winking pilot with a hot pink headset.','space-mate-avatar',500,141),
 ('programmer-socks-avatar','avatar','epic','Programmer Socks','Trans pride stripes and a terminal prompt for those late-night builds.','programmer-socks-avatar',800,142)
ON CONFLICT (code) DO NOTHING;
