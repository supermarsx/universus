-- Quick reactions to a countdown counted as proof of a program, and three such
-- findings banned a player before anybody had looked (ANT-005). So did gifts and
-- trades, where staff had set that. They do no longer.
-- Nobody is unbanned here: who played honestly is for a person to say, so every
-- such ban goes back into the queue of cases.

-- When a ban was put before staff again. Until its case is decided with
-- "banned", it does not count as an earlier ban.
ALTER TABLE account_suspensions ADD COLUMN IF NOT EXISTS review_asked_at TIMESTAMPTZ;

-- What was found by the old measure, or between two players, is weak evidence,
-- whatever was written then.
UPDATE antiabuse_findings SET is_strong = FALSE
WHERE is_strong AND (rule_key <> 'automation' OR evidence->>'level' IS NULL);

-- Transports, loans, trades and treasuries look the same among friends and among
-- cheats. Such a rule never bans before a person has confirmed the finding,
-- whatever the settings say. A setting of before gets a version that says so; the
-- old one stays in the history.
WITH latest AS (
    SELECT DISTINCT ON (rule_key) * FROM antiabuse_rule_versions ORDER BY rule_key, version DESC
), changed AS (
    INSERT INTO antiabuse_rule_versions (rule_key, version, mode, action, severity, window_hours,
            ban_hours, params, strong_evidence, reason)
    SELECT rule_key, version + 1, mode,
           CASE WHEN action IN ('temporary_ban', 'permanent_ban') THEN 'flag' ELSE action END,
           severity, window_hours, NULL, params, FALSE,
           'Update: this rule cannot ban before a person has confirmed the finding'
    FROM latest
    WHERE rule_key IN ('pushing', 'one_sided_trade', 'alliance_treasury')
      AND NOT is_reset
      AND (strong_evidence OR action IN ('temporary_ban', 'permanent_ban'))
    RETURNING rule_key, version
)
INSERT INTO admin_notifications (notification_type, priority, title, message, data)
SELECT 'antiabuse_rule_changed', 'high', 'An anti-cheat rule no longer bans by itself',
       'Findings of this rule count towards a ban when a person has confirmed them.',
       jsonb_build_object('rule', rule_key, 'version', version)
FROM changed;

-- Only for new settings: the versions of before stay as they were.
CREATE OR REPLACE FUNCTION antiabuse_rules_need_confirmation()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF NEW.rule_key IN ('pushing', 'one_sided_trade', 'alliance_treasury')
       AND (NEW.strong_evidence OR NEW.action IN ('temporary_ban', 'permanent_ban')) THEN
        RAISE EXCEPTION 'needs_confirmation: the rule % cannot ban by itself, a person has to confirm each finding first', NEW.rule_key
            USING ERRCODE = 'check_violation',
                  CONSTRAINT = 'antiabuse_rules_need_confirmation',
                  TABLE = 'antiabuse_rule_versions';
    END IF;
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS antiabuse_rules_need_confirmation ON antiabuse_rule_versions;
CREATE TRIGGER antiabuse_rules_need_confirmation
    BEFORE INSERT OR UPDATE OF rule_key, action, strong_evidence ON antiabuse_rule_versions
    FOR EACH ROW EXECUTE FUNCTION antiabuse_rules_need_confirmation();

ALTER TABLE antiabuse_findings DROP CONSTRAINT IF EXISTS antiabuse_findings_strong_check;
ALTER TABLE antiabuse_findings ADD CONSTRAINT antiabuse_findings_strong_check
    CHECK (NOT is_strong OR rule_key = 'automation');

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
              '$.findings[*] ? ((@.ruleKey == "automation" || @.ruleKey == "pushing"
                  || @.ruleKey == "one_sided_trade" || @.ruleKey == "alliance_treasury")
                  && !(@.verdict == "confirmed"))')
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
            'Please look at this automatic ban again (ban %s). Nobody had confirmed what it rests on. '
            'Regular pauses are no proof: '
            'an attentive player who sends a fleet again when its countdown ends produces them. '
            'Gifts, loans and trades happen among friends. If nothing else speaks for a breach, lift the ban and close the '
            'case without action. If it was right, close the case with the decision "banned".',
            array_to_string(player.ban_ids, ', ')));

        INSERT INTO admin_notifications (notification_type, priority, title, message, data)
        VALUES ('automatic_ban_to_review', CASE WHEN player.is_running THEN 'high' ELSE 'medium' END,
                'An automatic ban has to be looked at again',
                'Nobody had confirmed the findings, and they are no proof by themselves.',
                jsonb_build_object('caseId', review_id, 'userId', player.user_id,
                                   'universeId', player.universe_id, 'banIds', player.ban_ids,
                                   'isRunning', player.is_running));
    END LOOP;
END $$;
