//! Seeing the game as a player, without being able to change it (ACT-011,
//! ACT-012).
//!
//! A view is no session: it is not in `auth_sessions`, so every service refuses
//! its token. The API gateway alone asks [`Database::live_staff_view`], and
//! accepts the token for a fixed list of reads. The admin API has no key to sign
//! tokens with, so it hands out a code that the gateway takes once.

use std::collections::BTreeSet;

use platform_auth::LiveSession;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::{tell_player, Done, Work};
use crate::{Database, ShardRouter, StaffActor, StaffChange, StaffError, StaffRequest};

/// Every session id of a view begins with this, and no other does.
pub const STAFF_VIEW_PREFIX: &str = "view.";
pub const STAFF_VIEW_SECONDS: i64 = 15 * 60;
const CODE_SECONDS: i64 = 60;

/// What the gateway needs to sign a token for a view that was just opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenedStaffView {
    pub view_id: String,
    pub user_id: i32,
    pub username: String,
    pub universe_id: i64,
    pub auth_epoch: i64,
    pub ends_at_unix: i64,
}

fn digest(code: &str) -> Vec<u8> {
    Sha256::digest(code.as_bytes()).to_vec()
}

pub(super) async fn start(work: &Work<'_>, user_id: i32) -> Result<Done, StaffError> {
    let session_id = work.actor.session_id().ok_or(StaffError::SessionRequired)?;
    // One at a time on a shard, so that the banner is not about somebody else.
    let running = work
        .transaction
        .query(
            "SELECT id FROM staff_views
             WHERE staff_id = $1 AND ended_at IS NULL AND ends_at > now() FOR UPDATE",
            &[&work.staff_id],
        )
        .await?;
    if !running.is_empty() {
        return Err(StaffError::Conflict("view_already_open"));
    }
    let view_id = format!("{STAFF_VIEW_PREFIX}{}", platform_auth::generate_secure_id());
    let row = work
        .transaction
        .query_opt(
            "INSERT INTO staff_views
                (view_id, universe_id, user_id, staff_id, staff_session_id, reason, ends_at,
                 staff_home_shard_id)
             SELECT $1, universe_id, id, $3, $4, $5, now() + make_interval(secs => $6), $7
             FROM users WHERE id = $2 AND universe_id IS NOT NULL
               AND staff_can($3, universe_id, 'user:impersonate')
             RETURNING id, EXTRACT(EPOCH FROM ends_at)::BIGINT AS ends_at",
            &[
                &view_id,
                &user_id,
                &work.staff_id,
                &session_id,
                &work.reason,
                &(STAFF_VIEW_SECONDS as f64),
                &work.actor.home_shard_id(),
            ],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    Ok(Done::new(
        json!({}),
        json!({"viewId": row.get::<_, i64>("id"), "playerId": user_id,
               "endsAtUnix": row.get::<_, i64>("ends_at")}),
    ))
}

pub(super) async fn end(work: &Work<'_>, view_id: i64) -> Result<Done, StaffError> {
    let row = work
        .transaction
        .query_opt(
            "UPDATE staff_views SET ended_at = now(), code_digest = NULL
             WHERE id = $1 AND ended_at IS NULL AND ends_at > now()
             RETURNING opened_at IS NOT NULL AND player_told_at IS NULL AS tell",
            &[&view_id],
        )
        .await?
        .ok_or(StaffError::Conflict("view_over"))?;
    // If the code was never used, nobody has seen anything.
    if row.get("tell") {
        tell(work.transaction, view_id).await?;
    }
    Ok(Done::new(
        json!({"viewId": view_id, "open": true}),
        json!({"viewId": view_id, "open": false}),
    ))
}

async fn tell(
    transaction: &tokio_postgres::Transaction<'_>,
    view_id: i64,
) -> Result<(), StaffError> {
    let row = transaction
        .query_one(
            "UPDATE staff_views SET player_told_at = now() WHERE id = $1
             RETURNING user_id, reason, EXTRACT(EPOCH FROM started_at)::BIGINT AS started_at,
                       EXTRACT(EPOCH FROM LEAST(ended_at, ends_at))::BIGINT AS ended_at",
            &[&view_id],
        )
        .await?;
    let reason: String = row.get("reason");
    tell_player(
        transaction,
        row.get("user_id"),
        "account_viewed",
        json!({"reason": reason, "startedAtUnix": row.get::<_, i64>("started_at"),
               "endedAtUnix": row.get::<_, i64>("ended_at")}),
    )
    .await
}

const RUNNING: &str =
    "SELECT staff_view.view_id, users.id AS user_id, users.username, users.universe_id,
        users.auth_epoch, EXTRACT(EPOCH FROM staff_view.ends_at)::BIGINT AS ends_at,
        staff_view.staff_id, staff_view.staff_session_id, staff_view.staff_home_shard_id,
        universe_with_merged(users.universe_id) AS universe_family
     FROM staff_views AS staff_view
     JOIN users ON users.id = staff_view.user_id AND users.universe_id = staff_view.universe_id
     WHERE staff_view.ended_at IS NULL AND staff_view.ends_at > now()
       AND users.privacy_erased_at IS NULL
       AND staff_view.view_id = $1";

/// Asked on the shard of the staff account.
const MAY_LOOK: &str = "SELECT EXISTS (
        SELECT 1 FROM auth_sessions AS session
        WHERE session.session_id = $1 AND session.user_id = $2
          AND session.revoked_at IS NULL AND session.expires_at > now()
          AND staff_session_is_open(session.session_id)
    ) AND EXISTS (
        SELECT 1 FROM unnest($3::BIGINT[]) AS scope(universe_id)
        WHERE staff_can($2, scope.universe_id, 'user:impersonate')
    )";

/// The view, if whoever looks still may. `shards` are given if there are
/// several. A shard that does not answer is an error and never a yes.
async fn live(
    client: &impl tokio_postgres::GenericClient,
    shards: Option<&ShardRouter>,
    view_id: &str,
) -> Result<Option<OpenedStaffView>, StaffError> {
    let Some(row) = client.query_opt(RUNNING, &[&view_id]).await? else {
        return Ok(None);
    };
    let session: String = row.get("staff_session_id");
    let staff_id: i32 = row.get("staff_id");
    let universe_id: i64 = row.get("universe_id");
    // Visiting grants include universes merged on the player's shard. Resolve
    // them here, then check live grants and session on the staff member's home.
    let may = match home_of(&row, shards)? {
        None => {
            client
                .query_one(MAY_LOOK, &[&session, &staff_id, &vec![universe_id]])
                .await?
        }
        Some((_, home)) => {
            let family: Vec<i64> = row.get("universe_family");
            let home = home.pool.get().await?;
            home.query_one(MAY_LOOK, &[&session, &staff_id, &family])
                .await?
        }
    };
    Ok(may
        .get::<_, Option<bool>>(0)
        .unwrap_or(false)
        .then(|| opened(&row)))
}

/// The other shard that has the account of the staff member, if it is one.
fn home_of(
    view: &tokio_postgres::Row,
    shards: Option<&ShardRouter>,
) -> Result<Option<(String, Database)>, StaffError> {
    let Some(shard_id) = view.get::<_, Option<String>>("staff_home_shard_id") else {
        return Ok(None);
    };
    let home = shards
        .and_then(|shards| shards.shard(&shard_id))
        .map(|shard| shard.database().clone())
        .ok_or_else(|| StaffError::Database(format!("shard {shard_id} is not configured here")))?;
    Ok(Some((shard_id, home)))
}

fn opened(row: &tokio_postgres::Row) -> OpenedStaffView {
    OpenedStaffView {
        view_id: row.get("view_id"),
        user_id: row.get("user_id"),
        username: row.get("username"),
        universe_id: row.get("universe_id"),
        auth_epoch: row.get("auth_epoch"),
        ends_at_unix: row.get("ends_at"),
    }
}

impl Database {
    /// Advisory visibility of the view action, in one query per page. The
    /// actual command rechecks rank, rights, session, proof and reason.
    pub async fn staff_view_targets(
        &self,
        actor: &StaffActor,
        players: &[i32],
    ) -> Result<BTreeSet<i32>, StaffError> {
        if players.is_empty() || actor.session_id().is_none() {
            return Ok(BTreeSet::new());
        }
        let staff_id = actor.user_id().ok_or(StaffError::SessionRequired)?;
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let _hold = actor.vouched_in(&*transaction).await?;
        let rows = transaction
            .query(
                "SELECT id FROM users
             WHERE id = ANY($1::INTEGER[]) AND id <> $2
               AND universe_id > 0 AND privacy_erased_at IS NULL
               AND staff_can($2, universe_id, 'user:impersonate')
               AND staff_outranks($2, id, universe_id)",
                &[&players, &staff_id],
            )
            .await?;
        transaction.commit().await?;
        Ok(rows.iter().map(|row| row.get(0)).collect())
    }

    /// A code for the view this admin session just started. It works once,
    /// within a minute, and only its digest is stored.
    pub async fn issue_staff_view_code(
        &self,
        actor: &StaffActor,
        view_id: i64,
    ) -> Result<String, StaffError> {
        let code = platform_auth::generate_secure_id();
        let changed = self
            .pool
            .get()
            .await?
            .execute(
                "UPDATE staff_views
                 SET code_digest = $4, code_expires_at = now() + make_interval(secs => $5)
                 WHERE id = $1 AND staff_id = $2 AND staff_session_id = $3
                   AND opened_at IS NULL AND ended_at IS NULL AND ends_at > now()",
                &[
                    &view_id,
                    &actor.user_id(),
                    &actor.session_id(),
                    &digest(&code),
                    &(CODE_SECONDS as f64),
                ],
            )
            .await?;
        if changed == 1 {
            Ok(code)
        } else {
            Err(StaffError::Conflict("view_over"))
        }
    }

    /// Takes a code. `None` if it is unknown, used or too old.
    pub async fn open_staff_view(
        &self,
        code: &str,
        shards: Option<&ShardRouter>,
    ) -> Result<Option<OpenedStaffView>, StaffError> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let Some(taken) = transaction
            .query_opt(
                "UPDATE staff_views SET opened_at = now(), code_digest = NULL
                 WHERE code_digest = $1 AND code_expires_at > now() AND opened_at IS NULL
                   AND ended_at IS NULL AND ends_at > now()
                 RETURNING view_id",
                &[&digest(code)],
            )
            .await?
        else {
            return Ok(None);
        };
        let view = live(&*transaction, shards, taken.get("view_id")).await?;
        transaction.commit().await?;
        Ok(view)
    }

    /// The view behind a token, while it lasts: 15 minutes at most, and no
    /// longer than the admin session and the permission of the staff member.
    pub async fn live_staff_view(
        &self,
        user_id: &str,
        universe_id: Option<i64>,
        view_id: &str,
        shards: Option<&ShardRouter>,
    ) -> Result<Option<(OpenedStaffView, LiveSession)>, StaffError> {
        let client = self.pool.get().await?;
        Ok(live(&**client, shards, view_id)
            .await?
            .filter(|view| {
                view.user_id.to_string() == user_id && Some(view.universe_id) == universe_id
            })
            .map(|view| {
                let session = LiveSession {
                    // Never more than a player, whoever is looked at.
                    role: "player".to_string(),
                    ..LiveSession::default()
                };
                (view, session)
            }))
    }

    /// Ends a view from inside the game, as the staff member who looks. `false`
    /// if it is over already.
    pub async fn end_staff_view(
        &self,
        view_id: &str,
        address: Option<String>,
        shards: Option<&ShardRouter>,
    ) -> Result<bool, StaffError> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT id, staff_id, staff_session_id, staff_home_shard_id FROM staff_views
                 WHERE view_id = $1 AND ended_at IS NULL AND ends_at > now()",
                &[&view_id],
            )
            .await?;
        let Some(row) = row else {
            return Ok(false);
        };
        let number: i64 = row.get("id");
        let session: String = row.get("staff_session_id");
        let mut actor = StaffActor::session(row.get("staff_id"), &session, address);
        if let Some((shard_id, home)) = home_of(&row, shards)? {
            actor = actor.visiting(&shard_id, &home);
        }
        let request = StaffRequest {
            command_id: format!("view-end-{number}"),
            reason: None,
            change: StaffChange::EndView { view_id: number },
        };
        match self.staff_change(&actor, &request).await {
            Ok(_) => Ok(true),
            Err(StaffError::Conflict("view_over")) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Tells the players of views that ran out. Returns how many.
    pub async fn tell_viewed_players(&self, limit: i64) -> Result<u64, StaffError> {
        let mut client = self.pool.get().await?;
        let mut told = 0;
        for _ in 0..limit {
            let transaction = client.transaction().await?;
            let Some(row) = transaction
                .query_opt(
                    "SELECT id FROM staff_views WHERE player_told_at IS NULL AND opened_at IS NOT NULL
                       AND ends_at <= now()
                     ORDER BY ends_at LIMIT 1 FOR UPDATE SKIP LOCKED",
                    &[],
                )
                .await?
            else {
                break;
            };
            tell(&transaction, row.get("id")).await?;
            transaction.commit().await?;
            told += 1;
        }
        Ok(told)
    }
}
