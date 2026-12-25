-- Percentages in the same fixed order as gameplay::production::SOURCES.
-- The default gives every existing planet its previous production rates.
ALTER TABLE planets ADD COLUMN IF NOT EXISTS production_percentages INTEGER[]
    NOT NULL DEFAULT ARRAY[100,100,100,100,100,100]
    CONSTRAINT valid_production_percentages CHECK (
        array_dims(production_percentages) IS NOT DISTINCT FROM '[1:6]'
        AND production_percentages <@ ARRAY[0,10,20,30,40,50,60,70,80,90,100]
    );
COMMENT ON COLUMN planets.production_percentages IS
    'Percent of output and consumption: metal mine, crystal mine, deuterium synthesizer, solar plant, fusion reactor, solar satellite.';
