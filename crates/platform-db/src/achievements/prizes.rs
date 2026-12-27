//! A season prize can move once. Both accounts must prove control, and
//! both the debit and credit take place on one writable shard.
use super::{post_dark_matter, text, Database, DbResult, Transaction};
use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrizeDestination {
    pub id: i32,
    pub name: String,
    pub universe: String,
    pub universe_id: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferablePrize {
    pub season_id: i32,
    pub season: String,
    pub dark_matter: i32,
    pub cosmetic: Option<String>,
}

struct Pair {
    destination: PrizeDestination,
    source: i64,
    digest: Vec<u8>,
    balance: i32,
}

// Every transfer locks the two users in ascending ID order, even a transfer in
// the opposite direction. A change to either identity invalidates the proof.
async fn accounts(
    tx: &Transaction<'_>,
    winner: i32,
    receiver: i32,
    secret: &str,
) -> DbResult<Option<Pair>> {
    if winner == receiver || secret.len() != 43 {
        return Ok(None);
    }
    let rows = tx
        .query(
            "SELECT p.id, p.username, p.universe_id, p.auth_epoch, p.dark_matter, u.name,
                u.state = 'online' AND (u.launch_at IS NULL OR u.launch_at <= now()) AS open
         FROM users p JOIN universes u ON p.universe_id = u.id
         WHERE p.id IN ($1, $2) AND p.email_verified AND NOT p.is_bot AND NOT p.is_banned
           AND p.account_status = 'active' AND NOT p.privacy_restriction_active
           AND NOT p.privacy_erasure_pending AND p.privacy_erased_at IS NULL
         ORDER BY p.id FOR NO KEY UPDATE OF p FOR SHARE OF u",
            &[&winner, &receiver],
        )
        .await
        .map_err(text)?;
    if rows.len() != 2 {
        return Ok(None);
    }
    let (a, b) = if winner < receiver {
        (&rows[0], &rows[1])
    } else {
        (&rows[1], &rows[0])
    };
    let from: i64 = a.get("universe_id");
    let to: i64 = b.get("universe_id");
    if from == to || !b.get::<_, bool>("open") {
        return Ok(None);
    }
    // Lock both the source override and the global setting until the proof
    // or transfer commits. A receiver cannot opt in on a winner's behalf.
    let Some(policy) = tx
        .query_opt(
            "SELECT policy_revision FROM enabled_season_prize_sources
         WHERE universe_id=$1 AND EXISTS (SELECT FROM ladders
             WHERE universe_id=$1 AND cancelled_at IS NULL)
         FOR SHARE",
            &[&from],
        )
        .await
        .map_err(text)?
    else {
        return Ok(None);
    };
    let revision: &str = policy.get("policy_revision");
    let source_epoch: i64 = a.get("auth_epoch");
    let target_epoch: i64 = b.get("auth_epoch");
    let digest = platform_auth::refresh_token_digest(&format!(
        "season:{winner}:{source_epoch}:{from}:{receiver}:{target_epoch}:{to}:{revision}:{secret}"
    ))
    .to_vec();
    Ok(Some(Pair {
        source: from,
        destination: PrizeDestination {
            id: receiver,
            name: b.get("username"),
            universe: b.get("name"),
            universe_id: to,
        },
        digest,
        balance: a.get("dark_matter"),
    }))
}

impl Database {
    /// Also visible on an eligible destination even when that universe does
    /// not allow its own prizes to leave. No winner or award data is exposed.
    pub async fn prize_transfers_enabled(&self, player_id: i32) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(text)?;
        client
            .query_one(
                "SELECT EXISTS (
               SELECT FROM users p JOIN universes home ON home.id = p.universe_id
               CROSS JOIN enabled_season_prize_sources source
               JOIN ladders l ON l.universe_id = source.universe_id AND l.cancelled_at IS NULL
               WHERE p.id=$1 AND p.email_verified AND NOT p.is_bot AND NOT p.is_banned
                 AND p.account_status = 'active' AND NOT p.privacy_restriction_active
                 AND NOT p.privacy_erasure_pending AND p.privacy_erased_at IS NULL
                 AND home.id>0 AND home.merged_into IS NULL
                 AND (home.id = source.universe_id OR
                     (home.state='online' AND (home.launch_at IS NULL OR home.launch_at<=now())))
             )",
                &[&player_id],
            )
            .await
            .map(|row| row.get(0))
            .map_err(text)
    }

    /// Called while signed into the receiving account. No prize moves here.
    pub async fn prepare_prize_destination(
        &self,
        receiver: i32,
        winner_name: &str,
        secret: &str,
    ) -> DbResult<bool> {
        let mut client = self.pool.get().await.map_err(text)?;
        let tx = client.transaction().await.map_err(text)?;
        let Some(row) = tx
            .query_opt(
                "SELECT id FROM users WHERE lower(btrim(username)) = lower(btrim($1))",
                &[&winner_name],
            )
            .await
            .map_err(text)?
        else {
            return Ok(false);
        };
        let Some(pair) = accounts(&tx, row.get(0), receiver, secret).await? else {
            return Ok(false);
        };
        tx.execute("UPDATE users SET prize_proof_hash=$2, prize_proof_until=clock_timestamp()+interval '10 minutes' WHERE id=$1",
            &[&receiver,&pair.digest]).await.map_err(text)?;
        tx.commit().await.map_err(text)?;
        Ok(true)
    }

    pub async fn prize_destination(
        &self,
        winner: i32,
        receiver: i32,
        secret: &str,
    ) -> DbResult<Option<PrizeDestination>> {
        let mut client = self.pool.get().await.map_err(text)?;
        let tx = client.transaction().await.map_err(text)?;
        let Some(pair) = accounts(&tx, winner, receiver, secret).await? else {
            return Ok(None);
        };
        let valid = tx.query_opt("SELECT 1 FROM users WHERE id=$1 AND prize_proof_hash=$2 AND prize_proof_until>clock_timestamp()",
           &[&receiver,&pair.digest]).await.map_err(text)?.is_some();
        tx.commit().await.map_err(text)?;
        Ok(valid.then_some(pair.destination))
    }

    pub async fn transferable_prizes(&self, winner: i32) -> DbResult<Vec<TransferablePrize>> {
        let client = self.pool.get().await.map_err(text)?;
        let rows = client
            .query(
                "SELECT l.id, l.name, COALESCE(e.reward_dark_matter,0) AS dm,
                  CASE WHEN e.reward_cosmetic_granted THEN e.reward_cosmetic END AS cosmetic
             FROM ladder_entries e JOIN ladders l ON e.ladder_id=l.id
             JOIN enabled_season_prize_sources source ON source.universe_id=l.universe_id
             JOIN users p ON p.id=e.user_id AND p.universe_id=l.universe_id
             WHERE e.user_id=$1 AND e.reward_paid_at IS NOT NULL AND e.reward_transferred_at IS NULL
               AND p.email_verified AND NOT p.is_bot AND NOT p.is_banned AND p.account_status='active'
               AND NOT p.privacy_restriction_active AND NOT p.privacy_erasure_pending AND p.privacy_erased_at IS NULL
               AND (e.reward_dark_matter>0 OR e.reward_cosmetic_granted) AND l.closed_at IS NOT NULL
             ORDER BY l.id DESC",
                &[&winner],
            )
            .await
            .map_err(text)?;
        Ok(rows
            .iter()
            .map(|r| TransferablePrize {
                season_id: r.get("id"),
                season: r.get("name"),
                dark_matter: r.get("dm"),
                cosmetic: r.get("cosmetic"),
            })
            .collect())
    }

    /// The paid ladder entry is the idempotency key. A failure (including an
    /// already owned cosmetic) rolls back the proof consumption and both wallets.
    pub async fn transfer_season_prize(
        &self,
        winner: i32,
        receiver: i32,
        secret: &str,
        season: i32,
    ) -> DbResult<Result<(), &'static str>> {
        let mut client = self.pool.get().await.map_err(text)?;
        let tx = client.transaction().await.map_err(text)?;
        let Some(pair) = accounts(&tx, winner, receiver, secret).await? else {
            return Ok(Err("invalid"));
        };
        if tx
            .execute(
                "UPDATE users SET prize_proof_hash=NULL, prize_proof_until=NULL WHERE id=$1
            AND prize_proof_hash=$2 AND prize_proof_until>clock_timestamp()",
                &[&receiver, &pair.digest],
            )
            .await
            .map_err(text)?
            != 1
        {
            return Ok(Err("invalid"));
        }
        let to = pair.destination.universe_id;
        let Some(entry) = tx.query_opt("UPDATE ladder_entries e
            SET reward_transferred_at=clock_timestamp(), reward_destination_universe=$3
            FROM ladders l WHERE l.id=e.ladder_id AND e.user_id=$1 AND e.ladder_id=$2
              AND l.universe_id=$4
              AND e.reward_paid_at IS NOT NULL AND e.reward_transferred_at IS NULL AND l.closed_at IS NOT NULL
              AND (e.reward_dark_matter>0 OR e.reward_cosmetic_granted)
            RETURNING COALESCE(e.reward_dark_matter,0) AS dm, l.universe_id,
                      CASE WHEN e.reward_cosmetic_granted THEN e.reward_cosmetic END AS cosmetic",
            &[&winner,&season,&to,&pair.source]).await.map_err(text)? else {return Ok(Err("invalid"))};
        let amount: i32 = entry.get("dm");
        let from: i64 = entry.get("universe_id");
        if amount > 0 {
            if pair.balance < amount {
                return Ok(Err("balance"));
            }
            let reference = format!("season:{season}:{winner}");
            if !post_dark_matter(
                &tx,
                from,
                winner,
                -i64::from(amount),
                "season_transfer",
                &reference,
            )
            .await?
                || !post_dark_matter(
                    &tx,
                    to,
                    receiver,
                    i64::from(amount),
                    "season_transfer",
                    &reference,
                )
                .await?
            {
                return Ok(Err("invalid"));
            }
        }
        if let Some(code) = entry.get::<_, Option<String>>("cosmetic") {
            if tx
                .execute(
                    "UPDATE player_cosmetics SET user_id=$2,worn=FALSE,light_variant=FALSE
              WHERE user_id=$1 AND cosmetic_code=$3 AND source='season' AND reference=$4
              AND NOT EXISTS (SELECT FROM player_cosmetics WHERE user_id=$2 AND cosmetic_code=$3)",
                    &[&winner, &receiver, &code, &season.to_string()],
                )
                .await
                .map_err(text)?
                != 1
            {
                return Ok(Err("cosmetic"));
            }
        }
        tx.commit().await.map_err(text)?;
        Ok(Ok(()))
    }
}
