-- Keep a custom value (including 10 explicitly saved through the staff page).
ALTER TABLE promotion_settings ALTER COLUMN attempts_per_hour SET DEFAULT 5;
UPDATE promotion_settings SET attempts_per_hour=5
 WHERE attempts_per_hour=10 AND NOT EXISTS (
   SELECT 1 FROM staff_audit_log WHERE action='shop.code_attempts' AND result='done'
 );
ALTER TABLE promotion_settings
 ADD COLUMN lock_threshold INT NOT NULL DEFAULT 25 CHECK(lock_threshold BETWEEN 1 AND 1000),
 ADD COLUMN lock_hours INT NOT NULL DEFAULT 2 CHECK(lock_hours BETWEEN 1 AND 144),
 ADD COLUMN max_lock_hours INT NOT NULL DEFAULT 144 CHECK(max_lock_hours BETWEEN lock_hours AND 144),
 ADD COLUMN new_account_days INT NOT NULL DEFAULT 7 CHECK(new_account_days BETWEEN 0 AND 365);
-- Never store the attempted code. Use the existing security retention,
-- erasure and owner export rules. Only lock markers need 30 days of history.
ALTER TABLE promotion_attempts
 ADD COLUMN pending BOOLEAN NOT NULL DEFAULT FALSE,
 ADD COLUMN throttled BOOLEAN NOT NULL DEFAULT FALSE,
 ADD COLUMN locked_until TIMESTAMPTZ;

CREATE FUNCTION shop_code_policy(account_id INT) RETURNS JSONB LANGUAGE SQL STABLE AS $$
 SELECT jsonb_build_object('attemptsPerHour',attempts_per_hour,'lockThreshold',lock_threshold,
          'lockHours',lock_hours,'maxLockHours',max_lock_hours,'newAccountDays',new_account_days,
          'lockedUntil',(SELECT ceil(extract(epoch FROM max(locked_until)))::BIGINT
                         FROM promotion_attempts WHERE user_id=account_id AND locked_until>statement_timestamp()))
 FROM promotion_settings
$$;

-- Positive = reserved attempt, 0 = finished, -1 = hourly throttle, -2 = lock.
-- A NULL reservation begins a check; otherwise finalize a confirmed failure.
-- Only this player's code entry is affected. The lock never blocks login.
CREATE FUNCTION shop_code_attempt(account_id INT, reservation BIGINT) RETURNS BIGINT LANGUAGE plpgsql AS $$
DECLARE
    cfg promotion_settings%ROWTYPE;
    born TIMESTAMPTZ;
    stamp TIMESTAMPTZ;
    last_lock TIMESTAMPTZ;
    strikes INT;
    duration INT;
    row_id BIGINT;
    limited BOOLEAN;
BEGIN
    SELECT created_at INTO born FROM users WHERE id=account_id FOR NO KEY UPDATE;
    IF NOT FOUND THEN RETURN NULL; END IF;
    stamp := clock_timestamp();
    SELECT * INTO STRICT cfg FROM promotion_settings;
    DELETE FROM promotion_attempts WHERE user_id=account_id AND
        ((locked_until IS NULL AND attempted_at<stamp-interval '24 hours')
          OR (locked_until IS NOT NULL AND locked_until<stamp-interval '30 days'));
    SELECT max(locked_until),count(*) INTO last_lock,strikes FROM promotion_attempts
      WHERE user_id=account_id AND locked_until IS NOT NULL;
    IF last_lock>stamp THEN RETURN -2; END IF;
    IF reservation IS NULL THEN
        SELECT count(*)>=cfg.attempts_per_hour INTO limited FROM promotion_attempts
          WHERE user_id=account_id AND NOT throttled AND attempted_at>stamp-interval '1 hour'
            AND (last_lock IS NULL OR attempted_at>last_lock);
        INSERT INTO promotion_attempts(user_id,attempted_at,pending,throttled)
          VALUES(account_id,stamp,NOT limited,limited) RETURNING id INTO row_id;
        IF NOT limited THEN RETURN row_id; END IF;
    ELSE
        UPDATE promotion_attempts SET pending=false
          WHERE id=reservation AND user_id=account_id AND pending RETURNING id INTO row_id;
        IF NOT FOUND THEN RETURN 0; END IF;
    END IF;
    IF (SELECT count(*) FROM promotion_attempts WHERE user_id=account_id AND NOT pending
         AND (last_lock IS NULL OR attempted_at>last_lock)) >= cfg.lock_threshold THEN
        duration := cfg.lock_hours * (1 << LEAST(strikes,8));
        IF cfg.new_account_days>0 AND born>stamp-cfg.new_account_days*interval '24 hours' THEN
            duration := duration*2;
        END IF;
        UPDATE promotion_attempts SET locked_until=stamp+LEAST(duration,cfg.max_lock_hours)*interval '1 hour'
          WHERE id=row_id;
        RETURN -2;
    END IF;
    RETURN CASE WHEN reservation IS NULL THEN -1 ELSE 0 END;
END $$;
