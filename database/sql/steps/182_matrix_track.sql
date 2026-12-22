-- The Matrix, a loyalty track with ten levels (COS-009 to COS-011).

-- What gives points: `points` for every `per`.
--   visit     a day on which the player calls at the Matrix; `per` is 1
--   score     points of the player's score, by the highest score so far
--   purchase  Dark Matter paid in the shop
CREATE TABLE IF NOT EXISTS matrix_sources (
    source TEXT PRIMARY KEY CHECK (source IN ('visit', 'score', 'purchase')),
    points INTEGER NOT NULL CHECK (points BETWEEN 0 AND 10000),
    per BIGINT NOT NULL CHECK (per BETWEEN 1 AND 1000000000),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- So every level can be reached by play alone.
    CHECK (source <> 'visit' OR (points > 0 AND per = 1))
);
INSERT INTO matrix_sources (source, points, per) VALUES
    ('visit', 10, 1), ('score', 5, 1000), ('purchase', 1, 100)
ON CONFLICT DO NOTHING;

CREATE TABLE IF NOT EXISTS matrix_levels (
    level INTEGER PRIMARY KEY CHECK (level BETWEEN 1 AND 10),
    points BIGINT NOT NULL CHECK (points BETWEEN 1 AND 10000000),
    -- What the level gives: a cosmetic or a small booster (COS-010).
    cosmetic_code VARCHAR(60) REFERENCES cosmetics (code),
    -- A row of premium_items.
    booster_code VARCHAR(60),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (cosmetic_code IS NULL OR booster_code IS NULL)
);
INSERT INTO matrix_levels (level, points, cosmetic_code, booster_code) VALUES
    (1, 10, 'signal-badge', NULL),
    (2, 50, 'signal-avatar', NULL),
    (3, 120, NULL, 'booster-building'),
    (4, 250, 'signal-beacon', NULL),
    (5, 450, 'signal-hull', NULL),
    (6, 700, NULL, 'booster-production-bronze'),
    (7, 1000, 'signal-facade', NULL),
    (8, 1400, NULL, 'booster-research'),
    (9, 1900, 'architect-avatar', NULL),
    (10, 2500, 'architect-theme', NULL)
ON CONFLICT DO NOTHING;

-- One row per player and source. No list of days or purchases is kept here.
CREATE TABLE IF NOT EXISTS matrix_progress (
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    source TEXT NOT NULL CHECK (source IN ('visit', 'score', 'purchase', 'earlier')),
    points BIGINT NOT NULL DEFAULT 0 CHECK (points >= 0),
    -- score: the highest score that was counted.
    measure BIGINT NOT NULL DEFAULT 0,
    -- visit: the last day that was counted, in UTC.
    last_day DATE,
    PRIMARY KEY (user_id, source)
);

-- A level pays once.
CREATE TABLE IF NOT EXISTS matrix_claims (
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    level INTEGER NOT NULL CHECK (level BETWEEN 1 AND 10),
    answer JSONB NOT NULL DEFAULT '{}',
    claimed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, level)
);

-- Points from the table of step 10.
INSERT INTO matrix_progress (user_id, source, points)
SELECT user_id, 'earlier', matrix_points FROM matrix_theme_progress WHERE matrix_points > 0
ON CONFLICT DO NOTHING;
