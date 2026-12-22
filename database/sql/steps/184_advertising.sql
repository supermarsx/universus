-- Advertising (ADS-001 to ADS-013): what staff configure. Everything is off
-- until staff turn it on.

CREATE TABLE IF NOT EXISTS ad_settings (
    id BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (id),
    enabled BOOLEAN NOT NULL DEFAULT FALSE,
    third_party_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    -- Only players who say that they are this old get third-party ads.
    adult_age INTEGER NOT NULL DEFAULT 18 CHECK (adult_age BETWEEN 18 AND 21),
    -- Whether buying Dark Matter with money also removes ads (ADS-011).
    purchase_removes_ads BOOLEAN NOT NULL DEFAULT TRUE,
    -- Where house ads may lead. Exact hosts.
    link_hosts TEXT[] NOT NULL DEFAULT '{}',
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_by INTEGER REFERENCES users (id) ON DELETE SET NULL
);
INSERT INTO ad_settings DEFAULT VALUES ON CONFLICT DO NOTHING;

CREATE TABLE IF NOT EXISTS ad_placements (
    code VARCHAR(20) PRIMARY KEY,
    position INTEGER NOT NULL,
    enabled BOOLEAN NOT NULL DEFAULT FALSE,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
INSERT INTO ad_placements (code, position) VALUES
    ('sidebar', 1), ('footer', 2), ('overview', 3), ('rankings', 4)
ON CONFLICT DO NOTHING;

-- A network whose ads run in a sandboxed frame. The page may load frames from
-- `hosts` and from nowhere else.
CREATE TABLE IF NOT EXISTS ad_networks (
    id INTEGER PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    name VARCHAR(80) NOT NULL UNIQUE,
    privacy_url VARCHAR(500) NOT NULL CHECK (privacy_url LIKE 'https://%'),
    hosts TEXT[] NOT NULL CHECK (cardinality(hosts) BETWEEN 1 AND 5),
    enabled BOOLEAN NOT NULL DEFAULT FALSE,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- What players are asked: the networks with their hosts, and the age. A row is
-- never changed; a new network or another age makes a new version, for which
-- nobody has consented yet. The consent itself is in privacy_consents with
-- purpose 'advertising' and policy version 'ads-<version>'.
CREATE TABLE IF NOT EXISTS ad_consent_texts (
    version INTEGER PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    adult_age INTEGER NOT NULL,
    networks JSONB NOT NULL CHECK (jsonb_typeof(networks) = 'array'),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
INSERT INTO ad_consent_texts (adult_age, networks)
SELECT 18, '[]' WHERE NOT EXISTS (SELECT 1 FROM ad_consent_texts);

-- Decoded and written anew by the admin API, so it is an image and nothing else.
CREATE TABLE IF NOT EXISTS ad_images (
    id INTEGER PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    content_type TEXT NOT NULL CHECK (content_type IN ('image/png', 'image/jpeg')),
    width INTEGER NOT NULL CHECK (width BETWEEN 1 AND 2000),
    height INTEGER NOT NULL CHECK (height BETWEEN 1 AND 2000),
    content BYTEA NOT NULL CHECK (octet_length(content) BETWEEN 1 AND 2097152),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    created_by INTEGER REFERENCES users (id) ON DELETE SET NULL
);

CREATE TABLE IF NOT EXISTS ad_campaigns (
    id INTEGER PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    -- For staff.
    name VARCHAR(120) NOT NULL,
    enabled BOOLEAN NOT NULL DEFAULT FALSE,
    starts_at TIMESTAMPTZ NOT NULL,
    ends_at TIMESTAMPTZ,
    placements TEXT[] NOT NULL CHECK (cardinality(placements) > 0),
    -- Empty: all. There is no other targeting (ADS-007).
    pages TEXT[] NOT NULL DEFAULT '{}',
    languages TEXT[] NOT NULL DEFAULT '{}',
    -- Most views per player and UTC day. NULL: no limit.
    daily_cap INTEGER CHECK (daily_cap BETWEEN 1 AND 1000),
    -- How often it is chosen among those that fit.
    weight INTEGER NOT NULL DEFAULT 10 CHECK (weight BETWEEN 1 AND 100),
    -- A house ad: plain text in one language, an image and a link.
    text_language VARCHAR(10),
    title VARCHAR(40),
    body VARCHAR(120),
    action VARCHAR(24),
    link_url VARCHAR(1000) CHECK (link_url LIKE 'https://%'),
    link_host TEXT,
    image_id INTEGER REFERENCES ad_images (id) ON DELETE RESTRICT,
    image_text VARCHAR(120),
    -- An ad of a network: the address of the frame.
    network_id INTEGER REFERENCES ad_networks (id) ON DELETE RESTRICT,
    frame_url VARCHAR(1000) CHECK (frame_url LIKE 'https://%'),
    frame_host TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (ends_at > starts_at),
    CHECK (num_nonnulls(network_id, frame_url, frame_host) IN (0, 3)),
    CHECK (num_nonnulls(text_language, title, action, link_url, link_host)
           = CASE WHEN network_id IS NULL THEN 5 ELSE 0 END),
    CHECK (network_id IS NULL OR num_nonnulls(body, image_id, image_text) = 0),
    CHECK (image_id IS NOT NULL OR image_text IS NULL)
);
CREATE INDEX IF NOT EXISTS idx_ad_campaigns_network ON ad_campaigns (network_id);
CREATE INDEX IF NOT EXISTS idx_ad_campaigns_image ON ad_campaigns (image_id);
