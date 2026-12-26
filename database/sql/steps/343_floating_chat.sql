-- NULL keeps existing players on the administrator's defaults, independently
-- for each control, even after an unrelated appearance change.
ALTER TABLE theme_preferences
    ADD COLUMN IF NOT EXISTS floating_chat BOOLEAN,
    ADD COLUMN IF NOT EXISTS chat_position TEXT CHECK (chat_position IN ('left', 'right')),
    ADD COLUMN IF NOT EXISTS chat_unread BOOLEAN;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, is_public, is_editable, sort_order)
SELECT category_id, key, label, help, kind, initial, initial, FALSE, TRUE, position
FROM config_categories CROSS JOIN (VALUES
    (60, 'chat.floating_enabled', 'Floating chat',
     'Allow the floating chat panel. Disabling it keeps player preferences and the full chat page.', 'boolean', 'true'),
    (61, 'chat.floating_default', 'Show floating chat by default',
     'Show the panel launcher unless the player chooses otherwise.', 'boolean', 'true'),
    (62, 'chat.floating_position', 'Default floating chat side',
     'Side of the screen for the chat panel. Enter left or right.', 'string', 'right'),
    (63, 'chat.floating_unread', 'Show unread chat indicators by default',
     'Show unread activity in the launcher unless the player chooses otherwise.', 'boolean', 'true')
) AS settings(position, key, label, help, kind, initial)
WHERE category_name = 'moderation'
ON CONFLICT (parameter_key) DO NOTHING;
