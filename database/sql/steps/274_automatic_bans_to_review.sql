-- Quick reactions to a countdown counted as proof of a program, and three such
-- findings banned a player before anybody had looked (ANT-005). They do no longer.
-- Nobody is unbanned here: who played honestly is for a person to say, so every
-- such ban goes back into the queue of cases.

-- When a ban was put before staff again. Until its case is decided with
-- "banned", it does not count as an earlier ban.
ALTER TABLE account_suspensions ADD COLUMN IF NOT EXISTS review_asked_at TIMESTAMPTZ;

-- What was found by the old measure is weak evidence, whatever was written then.
UPDATE antiabuse_findings SET is_strong = FALSE
WHERE rule_key = 'automation' AND is_strong AND evidence->>'level' IS NULL;

DO $$
DECLARE
    player RECORD;
    review_id BIGINT;
BEGIN
    FOR player IN
        SELECT ban.user_id, users.universe_id, array_agg(ban.id ORDER BY ban.id) AS ban_ids,
               bool_or(ban.is_active AND ban.lifted_at IS NULL) AS is_running
        FROM account_suspensions AS ban
        JOIN users ON users.id = ban.user_id
        WHERE ban.rule_key IS NOT NULL
          AND ban.review_asked_at IS NULL
          -- A ban that staff have lifted needs no other look.
          AND ban.ended_by IS DISTINCT FROM 'staff'
          AND users.universe_id IS NOT NULL AND users.privacy_erased_at IS NULL
          -- Findings that a person had confirmed were looked at.
          AND jsonb_path_exists(ban.evidence,
              '$.findings[*] ? (@.ruleKey == "automation" && !(@.verdict == "confirmed"))')
        GROUP BY ban.user_id, users.universe_id
        ORDER BY ban.user_id
    LOOP
        INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
        VALUES (player.universe_id, 'anticheat', nextval('antiabuse_case_numbers'), player.user_id)
        ON CONFLICT (accused_id) WHERE subject_kind = 'anticheat' AND status = 'open'
        DO UPDATE SET last_reported_at = now()
        RETURNING id INTO review_id;

        -- Staff see in this case what the bans rest on. Findings from before a
        -- ban never lead to another one.
        UPDATE antiabuse_findings AS finding SET case_id = review_id
        FROM account_suspensions AS ban
        CROSS JOIN LATERAL jsonb_path_query(ban.evidence, '$.findings[*].id') AS cited (id)
        WHERE ban.id = ANY (player.ban_ids)
          AND finding.id = (cited.id #>> '{}')::BIGINT
          AND finding.user_id = player.user_id;

        UPDATE account_suspensions SET review_asked_at = now(), case_id = review_id
        WHERE id = ANY (player.ban_ids);

        INSERT INTO moderation_case_notes (case_id, note)
        VALUES (review_id, format(
            'Please look at this automatic ban again (ban %s). It rests on regular pauses between '
            'actions, and an attentive player who sends a fleet again when its countdown ends '
            'produces them too. If nothing else speaks for a program, lift the ban and close the '
            'case without action. If it was right, close the case with the decision "banned".',
            array_to_string(player.ban_ids, ', ')));

        INSERT INTO admin_notifications (notification_type, priority, title, message, data)
        VALUES ('automatic_ban_to_review', CASE WHEN player.is_running THEN 'high' ELSE 'medium' END,
                'An automatic ban has to be looked at again',
                'The rule that banned this player took quick reactions for a program.',
                jsonb_build_object('caseId', review_id, 'userId', player.user_id,
                                   'universeId', player.universe_id, 'banIds', player.ban_ids,
                                   'isRunning', player.is_running));
    END LOOP;
END $$;
