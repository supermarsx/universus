//! Session creation, refresh rotation, validation and revocation.

use deadpool_postgres::Transaction;
use platform_auth::{AcceptedTerms, AccountConditions, Claims, LiveSession, SessionLookup};
use tokio_postgres::Row;

use super::throttle::reset_throttles;
use super::types::{
    database_error, parse_account_id, validate_create_input, validate_digest,
    validate_optional_digest, AuthPrincipal, AuthRefreshRotateInput, AuthSessionCreateInput,
    AuthSessionError, AuthSessionIssue, AuthSessionProof, AuthSessionView,
};
use crate::{AccountRow, Database, DbResult};

const SESSION_TOUCH_INTERVAL_SECONDS: i64 = 60;

// A child never supplies its own primary credentials. Its original primary
// session must have been consumed by a switch, in this very refresh family.
// The lookup is informational. Issuance repeats these checks under row locks.
const SWITCH_SOURCE: &str = "
    FROM auth_sessions s
    JOIN users actor ON actor.id=s.user_id AND actor.universe_id=s.universe_id
    JOIN users p ON p.id=COALESCE(s.season_owner_id,s.user_id)
    JOIN auth_sessions original ON original.session_id=COALESCE(s.season_root_sid,s.session_id)
    WHERE s.session_id=$1 AND s.revoked_at IS NULL AND s.expires_at>now() AND NOT s.staff_site
      AND actor.auth_epoch=s.auth_epoch_at_issue AND NOT actor.password_change_required
      AND valid_season_session(actor,s.season_owner_id,s.season_owner_epoch)
      AND eligible_season_owner(p) AND NOT p.password_change_required
      AND original.user_id=p.id AND original.universe_id=p.universe_id
      AND original.auth_epoch_at_issue=p.auth_epoch AND original.season_owner_id IS NULL
      AND original.family_id=s.family_id AND NOT original.staff_site
      AND original.expires_at>=s.expires_at
      AND (s.season_owner_id IS NULL OR (original.revoked_at IS NOT NULL
           AND original.revoke_reason='linked_switch' AND s.season_root_sid IS NOT NULL))
      AND NOT EXISTS (SELECT FROM auth_second_factors f WHERE f.user_id=p.id
          AND f.confirmed_at IS NOT NULL AND (original.second_factor_at IS NULL
              OR original.second_factor_at < f.confirmed_at))";

impl Database {
    /// Verifies the complete durable authentication schema used at runtime.
    pub async fn auth_repository_ready(&self) -> DbResult<()> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "SELECT to_regclass('public.users') IS NOT NULL
                    AND to_regclass('public.auth_sessions') IS NOT NULL
                    AND to_regclass('public.auth_refresh_tokens') IS NOT NULL
                    AND to_regclass('public.auth_login_throttles') IS NOT NULL
                    AND to_regclass('public.auth_action_tokens') IS NOT NULL
                    AND to_regclass('public.auth_second_factors') IS NOT NULL
                    AND to_regclass('public.auth_recovery_codes') IS NOT NULL
                    AND to_regclass('public.auth_passkeys') IS NOT NULL
                    AND to_regclass('public.auth_passkey_challenges') IS NOT NULL
                    AND to_regclass('public.idx_auth_sessions_family_id') IS NOT NULL
                    AND EXISTS (
                        SELECT 1 FROM pg_constraint
                        WHERE conrelid = to_regclass('public.auth_login_throttles')
                          AND contype = 'c'
                          AND pg_get_constraintdef(oid) LIKE '%oauth_ip%'
                    )
                    AND (SELECT COUNT(*) = 5
                         FROM information_schema.columns
                         WHERE table_schema = 'public'
                           AND table_name = 'users'
                           AND column_name IN ('auth_epoch', 'is_banned',
                                               'privacy_restriction_active',
                                               'privacy_erasure_pending', 'password_hash'))
                    AND (SELECT COUNT(*) = 11
                         FROM information_schema.columns
                         WHERE table_schema = 'public'
                           AND table_name = 'auth_sessions'
                           AND column_name IN ('session_id', 'family_id', 'user_id',
                                               'auth_epoch_at_issue', 'expires_at', 'revoked_at',
                                               'authenticated_at', 'second_factor_at',
                                               'season_owner_id', 'season_owner_epoch', 'season_root_sid'))
                    AS ready",
                &[],
            )
            .await
            .map_err(|error| error.to_string())?;
        if row.get::<_, bool>("ready") {
            Ok(())
        } else {
            Err(
                "durable authentication schema is missing; run ordered database migrations"
                    .to_string(),
            )
        }
    }

    /// Resolve a live player session to its primary account on this shard.
    pub async fn linked_session_owner(
        &self,
        user_id: &str,
        sid: &str,
    ) -> DbResult<Option<(AccountRow, i64)>> {
        let Ok(user) = user_id.parse::<i32>() else {
            return Ok(None);
        };
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        let row = client
            .query_opt(
                &format!(
                    "SELECT p.id::text, p.username, p.email, p.password_hash, p.universe_id,
                             p.auth_epoch {SWITCH_SOURCE} AND s.user_id=$2"
                ),
                &[&sid, &user],
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(row.map(|row| {
            (
                AccountRow {
                    id: row.get(0),
                    username: row.get(1),
                    email: row.get(2),
                    password_hash: row.get(3),
                    role: "player".into(),
                    universe_id: row.get(4),
                    is_banned: false,
                },
                row.get(5),
            )
        }))
    }

    /// Creates a durable session and its first one-time refresh token.
    /// The oldest live sessions beyond the configured cap are revoked.
    pub async fn create_auth_session(
        &self,
        input: AuthSessionCreateInput,
    ) -> Result<AuthSessionIssue, AuthSessionError> {
        self.create_auth_session_with_proof(input, AuthSessionProof::default())
            .await
    }

    /// Like [`Self::create_auth_session`], recording how the person signed in.
    pub async fn create_auth_session_with_proof(
        &self,
        input: AuthSessionCreateInput,
        proof: AuthSessionProof,
    ) -> Result<AuthSessionIssue, AuthSessionError> {
        validate_create_input(&input)?;
        let account_id = parse_account_id(&input.account_id)?;
        // However the person signed in: a ban whose time is over is no ban.
        self.end_expired_ban(account_id)
            .await
            .map_err(|error| AuthSessionError::Database(error.to_string()))?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| AuthSessionError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(database_error)?;

        let mut family_id = input.family_id;
        let mut root_sid: Option<String> = None;
        if let Some((id, epoch)) = proof.season_owner {
            if proof.staff_site || proof.second_factor {
                return Err(AuthSessionError::AccountDisabled);
            }
            let sid = proof
                .season_session_id
                .as_ref()
                .ok_or(AuthSessionError::AccountDisabled)?;
            // Lock the actual source session as well as the owner. A fresh
            // login elsewhere cannot be presented in place of its proof.
            let recent = platform_auth::SessionRequirement::RECENT_PROOF
                .recent_proof_seconds
                .unwrap_or(0);
            let source = transaction
                .query_opt(
                    &format!(
                        "SELECT original.session_id, s.family_id {SWITCH_SOURCE}
                  AND p.id=$2 AND p.auth_epoch=$3 AND s.user_id<>$4
                  AND ($5 OR (s.season_owner_id IS NULL AND
                      s.authenticated_at BETWEEN now()-$6::BIGINT * interval '1 second' AND now()))
                  FOR UPDATE OF p,actor,s,original"
                    ),
                    &[sid, &id, &epoch, &account_id, &proof.linked_switch, &recent],
                )
                .await
                .map_err(database_error)?
                .ok_or(AuthSessionError::AccountDisabled)?;
            root_sid = Some(source.get(0));
            family_id = source.get(1);
            // Atomically consume the prior credential. A failed destination
            // check or insert rolls this back, including refresh revocation.
            transaction
                .execute(
                    "UPDATE auth_sessions SET revoked_at=now(), revoke_reason='linked_switch'
                 WHERE session_id=$1",
                    &[sid],
                )
                .await
                .map_err(database_error)?;
            transaction
                .execute(
                    "UPDATE auth_refresh_tokens SET revoked_at=now()
                 WHERE session_id=$1 AND revoked_at IS NULL",
                    &[sid],
                )
                .await
                .map_err(database_error)?;
        } else if proof.linked_switch || proof.season_session_id.is_some() {
            return Err(AuthSessionError::AccountDisabled);
        }
        let child = proof.season_owner.filter(|(id, _)| *id != account_id);
        let (owner_id, owner_epoch) = child.unzip();
        let account = if let Some((id, epoch)) = child {
            let row = transaction
                .query_opt(
                    "SELECT id::TEXT AS principal_id, username, email, 'player'::TEXT AS role,
                        universe_id, auth_epoch FROM users
                 WHERE id = $1 AND season_owner_id = $2 AND valid_season_session(users,$2,$3)
                 FOR UPDATE",
                    &[&account_id, &id, &epoch],
                )
                .await
                .map_err(database_error)?
                .ok_or(AuthSessionError::AccountDisabled)?;
            map_principal(&row)
        } else {
            locked_principal(&transaction, account_id).await?
        };
        if principal_disabled(&transaction, account_id, proof.password_hash.as_deref()).await? {
            return Err(AuthSessionError::AccountDisabled);
        }

        revoke_expired_sessions(&transaction, account_id).await?;
        cap_active_sessions(
            &transaction,
            account_id,
            input.max_active_sessions.saturating_sub(1),
            proof.staff_site,
        )
        .await?;

        let row = transaction
            .query_one(
                "INSERT INTO auth_sessions (
                    session_id, family_id, user_id, universe_id, auth_epoch_at_issue,
                    device_label, ip_digest, user_agent_digest, expires_at,
                    authenticated_at, second_factor_at, staff_site, client_network,
                    season_owner_id, season_owner_epoch, season_root_sid
                 ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8,
                           LEAST(now() + ($9::BIGINT * interval '1 second'),
                                 (SELECT expires_at FROM auth_sessions WHERE session_id=$17)),
                           CASE WHEN $16::TEXT IS NOT NULL THEN
                               (SELECT authenticated_at FROM auth_sessions WHERE session_id=$16)
                               WHEN NOT $11 THEN now() END,
                           CASE WHEN $10 THEN now() WHEN $14::INTEGER IS NULL THEN
                                (SELECT second_factor_at FROM auth_sessions WHERE session_id=$16)
                           END, $12, $13, $14, $15, CASE WHEN $14 IS NOT NULL THEN $16 END)
                 RETURNING EXTRACT(EPOCH FROM expires_at)::BIGINT AS expires_at_unix",
                &[
                    &input.session_id,
                    &family_id,
                    &account_id,
                    &account.universe_id,
                    &account.auth_epoch,
                    &input.device_label,
                    &input.ip_digest,
                    &input.user_agent_digest,
                    &input.refresh_expiry_seconds,
                    &proof.second_factor,
                    &(proof.needs_step_up || owner_id.is_some()),
                    &proof.staff_site,
                    &proof.client_network,
                    &owner_id,
                    &owner_epoch,
                    &root_sid,
                    &proof.season_session_id,
                ],
            )
            .await
            .map_err(database_error)?;
        transaction
            .execute(
                "INSERT INTO auth_refresh_tokens (
                    token_digest, session_id, generation, expires_at
                 ) SELECT $1, $2, 0, expires_at
                   FROM auth_sessions WHERE session_id = $2",
                &[&input.refresh_token_digest, &input.session_id],
            )
            .await
            .map_err(database_error)?;
        transaction
            .execute(
                "UPDATE users SET last_login = now() WHERE id = $1",
                &[&account_id],
            )
            .await
            .map_err(database_error)?;
        if root_sid.is_none() {
            reset_throttles(&transaction, &input.account_throttle_digest).await?;
        }
        transaction.commit().await.map_err(database_error)?;

        Ok(AuthSessionIssue {
            principal: account,
            session_id: input.session_id,
            family_id,
            expires_at_unix: row.get("expires_at_unix"),
        })
    }

    /// Whether a refresh token was issued here, also if it is used up: that has
    /// to end its session.
    pub async fn auth_refresh_token_exists(
        &self,
        token_digest: &[u8],
    ) -> Result<bool, AuthSessionError> {
        validate_digest(token_digest)?;
        let client = self.auth_client().await?;
        client
            .query_one(
                "SELECT EXISTS (
                    SELECT 1 FROM auth_refresh_tokens WHERE token_digest = $1) AS known",
                &[&token_digest],
            )
            .await
            .map(|row| row.get("known"))
            .map_err(database_error)
    }

    /// Atomically consumes one refresh token and installs its replacement.
    /// A consumed-token replay commits family-wide revocation before returning.
    pub async fn rotate_auth_refresh_token(
        &self,
        input: AuthRefreshRotateInput,
    ) -> Result<AuthSessionIssue, AuthSessionError> {
        validate_digest(&input.consumed_token_digest)?;
        validate_digest(&input.replacement_token_digest)?;
        validate_optional_digest(input.ip_digest.as_deref())?;
        validate_optional_digest(input.user_agent_digest.as_deref())?;
        if input.consumed_token_digest == input.replacement_token_digest {
            return Err(AuthSessionError::InvalidInput);
        }

        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| AuthSessionError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let row = transaction
            .query_opt(
                "SELECT token.session_id, token.generation, token.consumed_at IS NOT NULL AS consumed,
                        token.revoked_at IS NOT NULL AS token_revoked,
                        token.expires_at <= now() AS token_expired,
                        session.family_id, session.user_id,
                        EXTRACT(EPOCH FROM session.expires_at)::BIGINT AS expires_at_unix,
                        session.revoked_at IS NOT NULL AS session_revoked,
                        session.expires_at <= now() AS session_expired,
                        session.auth_epoch_at_issue,
                        users.id::TEXT AS principal_id, users.username, users.email,
                        CASE WHEN users.is_admin THEN 'admin' ELSE 'player' END AS role,
                        users.universe_id, users.auth_epoch, users.is_banned,
                        users.privacy_erasure_pending,
                        valid_season_session(users, session.season_owner_id,session.season_owner_epoch) IS TRUE AS owner_valid
                 FROM auth_refresh_tokens AS token
                 JOIN auth_sessions AS session ON session.session_id = token.session_id
                 JOIN users ON users.id = session.user_id
                           AND users.universe_id = session.universe_id
                 WHERE token.token_digest = $1
                 FOR UPDATE OF token, session, users",
                &[&input.consumed_token_digest],
            )
            .await
            .map_err(database_error)?;
        let Some(row) = row else {
            transaction.commit().await.map_err(database_error)?;
            return Err(AuthSessionError::InvalidToken);
        };

        let family_id: String = row.get("family_id");
        if row.get::<_, bool>("consumed") {
            revoke_family(&transaction, &family_id, "refresh_token_replay").await?;
            transaction.commit().await.map_err(database_error)?;
            return Err(AuthSessionError::ReplayDetected);
        }
        let invalid = !row.get::<_, bool>("owner_valid")
            || row.get::<_, bool>("token_revoked")
            || row.get::<_, bool>("token_expired")
            || row.get::<_, bool>("session_revoked")
            || row.get::<_, bool>("session_expired")
            || row.get::<_, bool>("is_banned")
            || row.get::<_, bool>("privacy_erasure_pending")
            || row.get::<_, i64>("auth_epoch_at_issue") != row.get::<_, i64>("auth_epoch");
        if invalid {
            revoke_family(&transaction, &family_id, "refresh_token_invalidated").await?;
            transaction.commit().await.map_err(database_error)?;
            return Err(AuthSessionError::InvalidToken);
        }

        let session_id: String = row.get("session_id");
        let generation = row.get::<_, i64>("generation");
        transaction
            .execute(
                "UPDATE auth_refresh_tokens
                 SET consumed_at = now()
                 WHERE token_digest = $1 AND consumed_at IS NULL",
                &[&input.consumed_token_digest],
            )
            .await
            .map_err(database_error)?;
        transaction
            .execute(
                "INSERT INTO auth_refresh_tokens (
                    token_digest, session_id, generation, parent_token_digest, expires_at
                 ) SELECT $1, $2, $3, $4, expires_at
                   FROM auth_sessions WHERE session_id = $2",
                &[
                    &input.replacement_token_digest,
                    &session_id,
                    &generation.saturating_add(1),
                    &input.consumed_token_digest,
                ],
            )
            .await
            .map_err(database_error)?;
        transaction
            .execute(
                "UPDATE auth_refresh_tokens SET replaced_by_digest = $2
                 WHERE token_digest = $1",
                &[
                    &input.consumed_token_digest,
                    &input.replacement_token_digest,
                ],
            )
            .await
            .map_err(database_error)?;
        transaction
            .execute(
                "UPDATE auth_sessions
                 SET rotation_counter = $2, last_used_at = now(),
                     ip_digest = COALESCE($3, ip_digest),
                     user_agent_digest = COALESCE($4, user_agent_digest),
                     client_network = COALESCE($5, client_network),
                     device_label = COALESCE(device_label, $6)
                 WHERE session_id = $1",
                &[
                    &session_id,
                    &generation.saturating_add(1),
                    &input.ip_digest,
                    &input.user_agent_digest,
                    &input.client_network,
                    &input.device_label,
                ],
            )
            .await
            .map_err(database_error)?;

        let issue = AuthSessionIssue {
            principal: map_principal(&row),
            session_id,
            family_id,
            expires_at_unix: row.get("expires_at_unix"),
        };
        transaction.commit().await.map_err(database_error)?;
        Ok(issue)
    }

    /// Record only the current authenticated game session. Normal session
    /// validation and token rotation continue to maintain last_used_at.
    pub async fn record_player_input(&self, user: i32, sid: &str) -> DbResult<()> {
        self.pool.get().await.map_err(|e| e.to_string())?.execute(
            "UPDATE auth_sessions AS s SET last_interaction_at = statement_timestamp()
             FROM users AS u WHERE s.session_id=$1 AND s.user_id=$2 AND u.id=s.user_id
               AND s.auth_epoch_at_issue=u.auth_epoch AND s.universe_id=u.universe_id
               AND NOT s.staff_site AND NOT u.is_bot AND s.revoked_at IS NULL
               AND s.expires_at > now() AND valid_season_session(u, s.season_owner_id, s.season_owner_epoch)
               AND (s.last_interaction_at IS NULL OR s.last_interaction_at < now() - INTERVAL '15 seconds')",
            &[&sid, &user],
        ).await.map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Whether a session is live and its account unrestricted. Request guards
    /// use [`platform_auth::authenticate_session`], which can tell a
    /// restricted account from an ended session.
    pub async fn validate_auth_session(
        &self,
        account_id: &str,
        session_id: &str,
        claim_auth_epoch: i64,
        claim_universe_id: Option<i64>,
    ) -> Result<bool, AuthSessionError> {
        Ok(self
            .live_auth_session(account_id, session_id, claim_auth_epoch, claim_universe_id)
            .await?
            .is_some_and(|session| !session.restricted))
    }

    /// Enforces account security flags, epoch equality, and a live session.
    /// Restricted accounts are returned as such; the caller limits them.
    pub async fn live_auth_session(
        &self,
        account_id: &str,
        session_id: &str,
        claim_auth_epoch: i64,
        claim_universe_id: Option<i64>,
    ) -> Result<Option<LiveSession>, AuthSessionError> {
        let account_id = parse_account_id(account_id)?;
        let Some(claim_universe_id) = claim_universe_id else {
            return Ok(None);
        };
        if session_id.trim().is_empty() || claim_auth_epoch < 0 || claim_universe_id <= 0 {
            return Ok(None);
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| AuthSessionError::Database(error.to_string()))?;
        let row = client
            .query_opt(
                // is_admin follows the superadmin role and no other.
                "SELECT CASE WHEN users.is_admin AND staff_session_is_open(session.session_id)
                             THEN 'superadmin' ELSE 'player' END AS role,
                        users.privacy_restriction_active AS restricted,
                        NOT users.email_verified AND users.verification_due_at <= now()
                            AS verification_overdue,
                        CASE WHEN NOT users.email_verified
                             THEN unix_seconds(users.verification_due_at) END
                            AS verification_due_at_unix,
                        accepted.terms_version, accepted.minimum_age,
                        GREATEST(0, EXTRACT(EPOCH FROM now() - session.authenticated_at))::BIGINT
                            AS proof_age_seconds,
                        session.authenticated_at IS NOT NULL AS proved,
                        factor.user_id IS NOT NULL AS second_factor_enrolled,
                        COALESCE(session.second_factor_at >= factor.confirmed_at, FALSE)
                            AS second_factor_verified,
                        session.staff_site,
                        session.season_owner_id IS NOT NULL AS seasonal,
                        session.last_used_at <= now() - ($5::BIGINT * interval '1 second')
                            AS touch
                 FROM auth_sessions AS session
                 JOIN users ON users.id = session.user_id
                           AND users.universe_id = session.universe_id
                 LEFT JOIN auth_second_factors AS factor
                           ON factor.user_id = users.id AND factor.confirmed_at IS NOT NULL
                 LEFT JOIN LATERAL (
                    SELECT terms_version, minimum_age FROM account_terms_acceptances
                    WHERE user_id = COALESCE(session.season_owner_id, users.id) ORDER BY accepted_at DESC LIMIT 1
                 ) AS accepted ON TRUE
                 WHERE session.session_id = $1
                   AND session.user_id = $2
                   AND users.auth_epoch = $3
                   AND session.auth_epoch_at_issue = $3
                   AND session.universe_id = $4
                   AND valid_season_session(users,session.season_owner_id,session.season_owner_epoch)
                   AND NOT users.is_banned
                   AND NOT users.privacy_erasure_pending
                   AND session.revoked_at IS NULL
                   AND session.expires_at > now()",
                &[
                    &session_id,
                    &account_id,
                    &claim_auth_epoch,
                    &claim_universe_id,
                    &SESSION_TOUCH_INTERVAL_SECONDS,
                ],
            )
            .await
            .map_err(database_error)?;
        let Some(row) = row else {
            return Ok(None);
        };
        if row.get::<_, bool>("touch") {
            client
                .execute(
                    "UPDATE auth_sessions SET last_used_at = now()
                     WHERE session_id = $1 AND revoked_at IS NULL",
                    &[&session_id],
                )
                .await
                .map_err(database_error)?;
        }
        Ok(Some(LiveSession {
            role: row.get("role"),
            restricted: row.get("restricted"),
            proof_age_seconds: row
                .get::<_, bool>("proved")
                .then(|| row.get("proof_age_seconds")),
            second_factor_verified: row.get("second_factor_verified"),
            second_factor_enrolled: row.get("second_factor_enrolled"),
            conditions: AccountConditions {
                verification_overdue: row.get("verification_overdue"),
                verification_due_at_unix: row.get("verification_due_at_unix"),
                accepted_terms: row
                    .get::<_, Option<String>>("terms_version")
                    .map(|version| AcceptedTerms {
                        version,
                        minimum_age: row.get("minimum_age"),
                    }),
            },
            staff_site: row.get("staff_site"),
            seasonal: row.get("seasonal"),
        }))
    }

    /// Records that the person proved again who they are ("step-up").
    pub async fn renew_auth_session_proof(
        &self,
        account_id: &str,
        session_id: &str,
        second_factor: bool,
    ) -> Result<bool, AuthSessionError> {
        let account_id = parse_account_id(account_id)?;
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| AuthSessionError::Database(error.to_string()))?;
        let updated = client
            .execute(
                "UPDATE auth_sessions
                 SET authenticated_at = now(),
                     second_factor_at = CASE WHEN $3 THEN now() ELSE second_factor_at END
                 WHERE session_id = $1 AND user_id = $2 AND season_owner_id IS NULL
                   AND revoked_at IS NULL AND expires_at > now()",
                &[&session_id, &account_id, &second_factor],
            )
            .await
            .map_err(database_error)?;
        Ok(updated == 1)
    }

    pub async fn list_auth_sessions(
        &self,
        account_id: &str,
    ) -> Result<Vec<AuthSessionView>, AuthSessionError> {
        let account_id = parse_account_id(account_id)?;
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| AuthSessionError::Database(error.to_string()))?;
        let rows = client
            .query(
                "SELECT session_id, device_label, staff_site, client_network,
                        EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at_unix,
                        EXTRACT(EPOCH FROM last_used_at)::BIGINT AS last_used_at_unix,
                        EXTRACT(EPOCH FROM expires_at)::BIGINT AS expires_at_unix,
                        EXTRACT(EPOCH FROM revoked_at)::BIGINT AS revoked_at_unix
                 FROM auth_sessions
                 WHERE user_id = $1
                   -- A higher epoch of the account has ended these without a mark.
                   AND (revoked_at IS NOT NULL OR auth_epoch_at_issue =
                        (SELECT auth_epoch FROM users WHERE id = $1))
                 ORDER BY created_at DESC, session_id DESC
                 LIMIT 100",
                &[&account_id],
            )
            .await
            .map_err(database_error)?;
        Ok(rows.iter().map(map_session_view).collect())
    }

    pub async fn revoke_auth_session(
        &self,
        account_id: &str,
        session_id: &str,
    ) -> Result<bool, AuthSessionError> {
        let account_id = parse_account_id(account_id)?;
        if session_id.trim().is_empty() {
            return Err(AuthSessionError::InvalidInput);
        }
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| AuthSessionError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let updated = transaction
            .execute(
                "UPDATE auth_sessions
                 SET revoked_at = COALESCE(revoked_at, now()),
                     revoke_reason = COALESCE(revoke_reason, 'user_revoked')
                 WHERE session_id = $1 AND user_id = $2 AND revoked_at IS NULL",
                &[&session_id, &account_id],
            )
            .await
            .map_err(database_error)?;
        // Only for a session this account owned and just ended: the id may be
        // somebody else's.
        if updated == 1 {
            transaction
                .execute(
                    "UPDATE auth_refresh_tokens
                     SET revoked_at = COALESCE(revoked_at, now())
                     WHERE session_id = $1 AND revoked_at IS NULL",
                    &[&session_id],
                )
                .await
                .map_err(database_error)?;
        }
        transaction.commit().await.map_err(database_error)?;
        Ok(updated == 1)
    }

    pub async fn revoke_all_auth_sessions(
        &self,
        account_id: &str,
    ) -> Result<u64, AuthSessionError> {
        let account_id = parse_account_id(account_id)?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| AuthSessionError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(database_error)?;
        // Serialize against both primary and linked issuance before revoking.
        transaction
            .query_opt(
                "SELECT id FROM users WHERE id = $1 FOR UPDATE",
                &[&account_id],
            )
            .await
            .map_err(database_error)?;
        let updated = transaction
            .execute(
                "UPDATE auth_sessions
                 SET revoked_at = COALESCE(revoked_at, now()),
                     revoke_reason = COALESCE(revoke_reason, 'user_revoked_all')
                 WHERE user_id = $1 AND revoked_at IS NULL",
                &[&account_id],
            )
            .await
            .map_err(database_error)?;
        transaction
            .execute(
                "UPDATE auth_refresh_tokens AS token
                 SET revoked_at = COALESCE(token.revoked_at, now())
                 FROM auth_sessions AS session
                 WHERE session.user_id = $1
                   AND token.session_id = session.session_id
                   AND token.revoked_at IS NULL",
                &[&account_id],
            )
            .await
            .map_err(database_error)?;
        // A single-session logout (including a switch into a season) leaves
        // the owner epoch alone. Signing out everywhere also ends linked play.
        transaction.execute("UPDATE users SET auth_epoch = auth_epoch + 1 WHERE id = $1 AND season_owner_id IS NULL", &[&account_id]).await.map_err(database_error)?;
        transaction.commit().await.map_err(database_error)?;
        Ok(updated)
    }
}

impl SessionLookup for Database {
    async fn live_session(
        &self,
        _token: &str,
        claims: &Claims,
    ) -> Result<Option<LiveSession>, String> {
        let Some(session_id) = claims.sid.as_deref() else {
            return Ok(None);
        };
        match self
            .live_auth_session(
                &claims.sub,
                session_id,
                claims.auth_epoch,
                claims.universe_id,
            )
            .await
        {
            Ok(session) => Ok(session),
            // A subject that is no account id cannot have a session.
            Err(AuthSessionError::InvalidInput) => Ok(None),
            Err(error) => Err(format!("{error:?}")),
        }
    }
}

pub(crate) async fn locked_principal(
    transaction: &Transaction<'_>,
    account_id: i32,
) -> Result<AuthPrincipal, AuthSessionError> {
    transaction
        .query_opt(
            "SELECT id::TEXT AS principal_id, username, email,
                    CASE WHEN is_admin THEN 'admin' ELSE 'player' END AS role,
                    universe_id, auth_epoch
             FROM users WHERE id = $1 AND season_owner_id IS NULL AND password_hash <> '!season!' FOR UPDATE",
            &[&account_id],
        )
        .await
        .map_err(database_error)?
        .map(|row| map_principal(&row))
        .ok_or(AuthSessionError::AccountDisabled)
}

/// Restricted accounts are not disabled: they may sign in for their privacy
/// functions.
async fn principal_disabled(
    transaction: &Transaction<'_>,
    account_id: i32,
    checked_password_hash: Option<&str>,
) -> Result<bool, AuthSessionError> {
    let row = transaction
        .query_one(
            "SELECT is_banned OR privacy_erasure_pending OR universe_id IS NULL
                    OR ($2::TEXT IS NOT NULL AND password_hash IS DISTINCT FROM $2)
                    AS disabled, password_change_required
             FROM users WHERE id = $1",
            &[&account_id, &checked_password_hash],
        )
        .await
        .map_err(database_error)?;
    if !row.get::<_, bool>("disabled") && row.get::<_, bool>("password_change_required") {
        return Err(AuthSessionError::PasswordChangeRequired);
    }
    Ok(row.get("disabled"))
}

async fn revoke_expired_sessions(
    transaction: &Transaction<'_>,
    account_id: i32,
) -> Result<(), AuthSessionError> {
    transaction
        .execute(
            "UPDATE auth_refresh_tokens AS token
             SET revoked_at = COALESCE(token.revoked_at, now())
             FROM auth_sessions AS session
             WHERE session.user_id = $1
               AND session.expires_at <= now()
               AND token.session_id = session.session_id
               AND token.revoked_at IS NULL",
            &[&account_id],
        )
        .await
        .map_err(database_error)?;
    transaction
        .execute(
            "UPDATE auth_sessions
             SET revoked_at = COALESCE(revoked_at, now()),
                 revoke_reason = COALESCE(revoke_reason, 'expired')
             WHERE user_id = $1 AND expires_at <= now() AND revoked_at IS NULL",
            &[&account_id],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}

async fn cap_active_sessions(
    transaction: &Transaction<'_>,
    account_id: i32,
    sessions_to_keep: usize,
    staff_site: bool,
) -> Result<(), AuthSessionError> {
    let keep = i64::try_from(sessions_to_keep).unwrap_or(i64::MAX);
    let rows = transaction
        .query(
            "SELECT session_id FROM auth_sessions
             WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > now()
               AND staff_site = $3
             ORDER BY last_used_at DESC, created_at DESC, session_id DESC
             OFFSET $2",
            &[&account_id, &keep, &staff_site],
        )
        .await
        .map_err(database_error)?;
    let victims: Vec<String> = rows.iter().map(|row| row.get("session_id")).collect();
    if victims.is_empty() {
        return Ok(());
    }
    transaction
        .execute(
            "UPDATE auth_refresh_tokens SET revoked_at = COALESCE(revoked_at, now())
             WHERE session_id = ANY($1) AND revoked_at IS NULL",
            &[&victims],
        )
        .await
        .map_err(database_error)?;
    transaction
        .execute(
            "UPDATE auth_sessions
             SET revoked_at = COALESCE(revoked_at, now()),
                 revoke_reason = COALESCE(revoke_reason, 'session_limit')
             WHERE session_id = ANY($1) AND revoked_at IS NULL",
            &[&victims],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}

async fn revoke_family(
    transaction: &Transaction<'_>,
    family_id: &str,
    reason: &str,
) -> Result<(), AuthSessionError> {
    transaction
        .execute(
            "UPDATE auth_refresh_tokens AS token
             SET revoked_at = COALESCE(token.revoked_at, now())
             FROM auth_sessions AS session
             WHERE session.family_id = $1
               AND token.session_id = session.session_id
               AND token.revoked_at IS NULL",
            &[&family_id],
        )
        .await
        .map_err(database_error)?;
    transaction
        .execute(
            "UPDATE auth_sessions
             SET revoked_at = COALESCE(revoked_at, now()),
                 revoke_reason = COALESCE(revoke_reason, $2)
             WHERE family_id = $1 AND revoked_at IS NULL",
            &[&family_id, &reason],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}

fn map_principal(row: &Row) -> AuthPrincipal {
    AuthPrincipal {
        user_id: row.get("principal_id"),
        username: row.get("username"),
        email: row.get("email"),
        role: row.get("role"),
        universe_id: row.get("universe_id"),
        auth_epoch: row.get("auth_epoch"),
    }
}

fn map_session_view(row: &Row) -> AuthSessionView {
    AuthSessionView {
        session_id: row.get("session_id"),
        device_label: row.get("device_label"),
        client_network: row.get("client_network"),
        created_at_unix: row.get("created_at_unix"),
        last_used_at_unix: row.get("last_used_at_unix"),
        expires_at_unix: row.get("expires_at_unix"),
        revoked_at_unix: row.get("revoked_at_unix"),
        staff_site: row.get("staff_site"),
    }
}
