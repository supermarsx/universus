-- Player-controlled in-game notifications only. Do not copy chat into email or SMS.
INSERT INTO notification_types
    (type_name, category, description, default_priority, icon, is_mandatory, outbound_category, email_allowed, sms_allowed)
VALUES ('chat_mention', 'system', 'A player mentioned you in global chat', 2, 'message', FALSE, NULL, FALSE, FALSE)
ON CONFLICT (type_name) DO NOTHING;
