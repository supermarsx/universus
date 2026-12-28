-- Distinct queues preserve the reported version even after a profile edit.
ALTER TABLE moderation_cases DROP CONSTRAINT IF EXISTS moderation_cases_subject_kind_check;
ALTER TABLE moderation_cases ADD CONSTRAINT moderation_cases_subject_kind_check
    CHECK (subject_kind IN ('private_message', 'alliance_circular', 'chat_line', 'player_name',
                            'alliance_text', 'anticheat', 'player_profile', 'player_bio', 'alliance_name', 'world_name'));
