-- Staff conversations are deliberately separate from player chat and its feeds.
INSERT INTO permissions(name, description) VALUES ('staff:chat','Read and send messages in staff channels')
ON CONFLICT (name) DO NOTHING;
INSERT INTO role_permissions(role_id, permission_id)
SELECT r.id, p.id FROM roles r CROSS JOIN permissions p
WHERE p.name = 'staff:chat' AND r.protected AND r.name <> 'superadmin'
ON CONFLICT DO NOTHING;

-- Reserve room zero of each universe for its always-present General channel.
-- A universe merge must not silently give the destination staff access.
CREATE TABLE staff_chat_channels (
    id BIGINT PRIMARY KEY,
    scope_id BIGINT NOT NULL REFERENCES universes(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 48),
    creator_id INTEGER NOT NULL,
    command_id TEXT NOT NULL,
    CHECK (id / 100 = scope_id AND id % 100 BETWEEN 1 AND 31),
    UNIQUE (scope_id, creator_id, command_id)
);
CREATE UNIQUE INDEX staff_chat_channel_names ON staff_chat_channels(scope_id, lower(name));
CREATE TABLE staff_chat_lines (
    id BIGSERIAL PRIMARY KEY,
    scope_id BIGINT NOT NULL REFERENCES universes(id) ON DELETE CASCADE,
    channel_id BIGINT NOT NULL CHECK (channel_id / 100 = scope_id),
    user_id INTEGER NOT NULL,
    command_id TEXT NOT NULL,
    text TEXT NOT NULL CHECK (char_length(text) BETWEEN 1 AND 1000),
    sent_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    UNIQUE (scope_id, user_id, command_id)
);
CREATE INDEX staff_chat_history ON staff_chat_lines(channel_id, id DESC);
CREATE INDEX staff_chat_recent ON staff_chat_lines(scope_id, user_id, sent_at DESC);
INSERT INTO universe_move_exceptions(table_name, kind, condition) VALUES
    ('staff_chat_channels', 'universe', 'scope_id = ANY ($1)'),
    ('staff_chat_lines', 'universe', 'scope_id = ANY ($1)');
