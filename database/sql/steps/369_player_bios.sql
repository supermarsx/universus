-- Plain public text on a same-universe player profile. Preserve spaces for artwork.
ALTER TABLE users ADD COLUMN IF NOT EXISTS bio TEXT NOT NULL DEFAULT ''
    CHECK (char_length(bio) <= 5000);
