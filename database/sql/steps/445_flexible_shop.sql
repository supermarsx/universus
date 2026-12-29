INSERT INTO config_categories(category_name, display_name, description, sort_order)
VALUES ('flex_shop','Flexible shop and limited editions','Set contract lengths, custom pack prices and sales limits per Matrix item in each universe.',71)
ON CONFLICT (category_name) DO NOTHING;
INSERT INTO config_parameters(category_id,parameter_key,parameter_name,description,data_type,current_value,
    default_value,min_value,max_value,validation_rules,is_public,is_editable)
SELECT category_id, 'flex_shop.' || key, label, help, kind, initial, initial, minimum, maximum,
    CASE WHEN kind='number' THEN '{"integer":true}'::jsonb END, FALSE, TRUE
FROM config_categories CROSS JOIN (VALUES
 ('officers','Flexible officers','Offer custom officer contracts alongside fixed durations.','boolean','false',NULL,NULL),
 ('boosters','Flexible boosters','Offer custom booster durations.','boolean','false',NULL,NULL),
 ('packs','Custom resource packs','Let players spend their entire eligible Dark Matter balance on resources after confirmation.','boolean','false',NULL,NULL),
 ('min_days','Shortest contract','Minimum flexible duration in days.','number','1',1,365),
 ('max_days','Longest contract','Maximum flexible duration in days.','number','60',1,365),
 ('short_premium','Short contract surcharge','Percentage added at minimum duration. Falls to zero at maximum duration.','number','50',0,500),
 ('pack_min','Minimum pack balance','Least Dark Matter eligible for a full-balance pack.','number','100',1,1000000000),
 ('pack_max','Maximum pack balance','Largest Dark Matter balance eligible for a custom pack.','number','100000',1,1000000000),
 ('pack_premium','Custom pack surcharge','Percentage markup at maximum balance. Doubles at minimum balance.','number','20',0,500),
 ('common','Common sales limit','Lifetime sales per common cosmetic in each universe. Zero means unlimited. Global stock limits still apply.','number','0',0,1000000000),
 ('rare','Rare sales limit','Lifetime sales per rare cosmetic in each universe. Zero means unlimited. Global stock limits still apply.','number','1000',0,1000000000),
 ('epic','Epic sales limit','Lifetime sales per epic cosmetic in each universe. Zero means unlimited. Global stock limits still apply.','number','100',0,1000000000),
 ('legendary','Legendary sales limit','Lifetime sales per legendary cosmetic in each universe. Zero means unlimited. Global stock limits still apply.','number','10',0,1000000000)
) AS settings(key,label,help,kind,initial,minimum,maximum)
WHERE category_name='flex_shop' ON CONFLICT (parameter_key) DO NOTHING;

CREATE FUNCTION valid_flex_settings() RETURNS boolean LANGUAGE sql STABLE AS $$
 WITH defaults AS (
   SELECT jsonb_object_agg(parameter_key,current_value) AS data FROM config_parameters
   WHERE parameter_key IN ('flex_shop.min_days','flex_shop.max_days','flex_shop.pack_min','flex_shop.pack_max')
 ), policies AS (
   SELECT data AS cfg FROM defaults UNION ALL SELECT data || game_settings FROM defaults CROSS JOIN universes
 )
 SELECT bool_and((cfg->>'flex_shop.min_days')::int <= (cfg->>'flex_shop.max_days')::int AND
                 (cfg->>'flex_shop.pack_min')::int <= (cfg->>'flex_shop.pack_max')::int) FROM policies
$$;

-- Keep anonymous lifetime totals even when a buyer leaves. Take the writer
-- lock before the initial count so that no sale falls between it and the trigger.
LOCK TABLE premium_purchases IN SHARE ROW EXCLUSIVE MODE;
CREATE TABLE cosmetic_sales (
    universe_id BIGINT NOT NULL REFERENCES universes(id) ON DELETE CASCADE,
    item_code TEXT NOT NULL,
    sold BIGINT NOT NULL CHECK (sold > 0),
    PRIMARY KEY (universe_id,item_code)
);
INSERT INTO cosmetic_sales(universe_id,item_code,sold)
SELECT u.universe_id,p.item_code,count(*)
FROM premium_purchases p JOIN users u ON u.id=p.user_id
WHERE p.item->>'category'='cosmetic'
GROUP BY u.universe_id,p.item_code;

CREATE FUNCTION count_cosmetic_sale() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO cosmetic_sales(universe_id,item_code,sold)
    VALUES ((SELECT universe_id FROM users WHERE id=NEW.user_id),NEW.item_code,1)
    ON CONFLICT (universe_id,item_code) DO UPDATE SET sold=cosmetic_sales.sold+1;
    RETURN NEW;
END;
$$;
CREATE TRIGGER record_cosmetic_sale AFTER INSERT ON premium_purchases
FOR EACH ROW WHEN (NEW.item->>'category'='cosmetic') EXECUTE FUNCTION count_cosmetic_sale();

CREATE FUNCTION cosmetic_edition(p_user INT, p_code TEXT, p_rarity TEXT)
RETURNS TABLE(cap INTEGER,sold BIGINT) LANGUAGE sql STABLE AS $$
 SELECT COALESCE(u.game_settings->>c.parameter_key,c.current_value,'0')::INT,COALESCE(s.sold,0)
 FROM users x JOIN universes u ON u.id=x.universe_id
 LEFT JOIN config_parameters c ON c.parameter_key='flex_shop.'||p_rarity
 LEFT JOIN cosmetic_sales s ON s.universe_id=u.id AND s.item_code=p_code
 WHERE x.id=p_user
$$;
