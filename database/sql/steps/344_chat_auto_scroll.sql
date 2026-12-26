-- Follow new messages independently of whether the chat dock is available.
-- Existing accounts inherit the default until they choose a value.
ALTER TABLE theme_preferences ADD COLUMN IF NOT EXISTS chat_auto_scroll BOOLEAN;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, is_public, is_editable, sort_order)
SELECT category_id, key, label, help, 'boolean', 'true', 'true', FALSE, TRUE, position
FROM config_categories CROSS JOIN (VALUES
    (64, 'chat.auto_scroll_enabled', 'Chat auto-scroll',
     'Allow automatic scrolling to new messages on the chat page and in floating chat. Saved choices are kept when disabled.'),
    (65, 'chat.auto_scroll_default', 'Scroll to new messages by default',
     'Follow new messages unless the player chooses otherwise. Requires chat auto-scroll to be enabled.')
) AS settings(position, key, label, help)
WHERE category_name = 'moderation'
ON CONFLICT (parameter_key) DO NOTHING;
