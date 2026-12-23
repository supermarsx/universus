//! The directory and the shards were restored each by itself, to the same time.
//! That is close, not equal: this finds what is in one and not in the other
//! (BKP-005).

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use super::text;
use crate::{Database, DbResult};

impl Database {
    /// Compares this directory with its shards. With `repair`, entries without
    /// an account go, and accounts without an entry are queued for the gateway,
    /// which enters them within seconds of its start.
    pub async fn check_directory(
        &self,
        shards: &[(String, Database)],
        repair: bool,
    ) -> DbResult<Value> {
        let mut client = self.recovery_client().await?;
        // Nobody reserves a name while this looks.
        let transaction = client.transaction().await.map_err(text)?;
        let mut problems: Vec<Value> = Vec::new();
        let mut placed: HashMap<i64, String> = HashMap::new();
        for row in transaction
            .query("SELECT universe_id, shard_id FROM directory_universes", &[])
            .await
            .map_err(text)?
        {
            placed.insert(row.get(0), row.get(1));
        }
        let mut entries: HashMap<i64, HashMap<i32, (i64, String)>> = HashMap::new();
        for row in transaction
            .query(
                "SELECT id, universe_id, user_id, username_normalized FROM directory_accounts
                 WHERE user_id IS NOT NULL FOR UPDATE",
                &[],
            )
            .await
            .map_err(text)?
        {
            entries.entry(row.get("universe_id")).or_default().insert(
                row.get("user_id"),
                (row.get("id"), row.get("username_normalized")),
            );
        }

        let several = shards.len() > 1;
        let mut summary = Vec::new();
        let (mut stale, mut queued) = (Vec::<i64>::new(), 0);
        for (shard_id, database) in shards {
            let game = database.recovery_client().await?;
            let universes: HashSet<i64> = game
                .query("SELECT id::BIGINT FROM universes WHERE id > 0", &[])
                .await
                .map_err(|error| format!("shard {shard_id}: {}", text(error)))?
                .iter()
                .map(|row| row.get(0))
                .collect();
            for universe in &universes {
                match placed.get(universe) {
                    Some(at) if at != shard_id => problems.push(json!({
                        "what": "universe_on_two_shards", "universeId": universe,
                        "shard": shard_id, "directorySays": at,
                    })),
                    _ => {}
                }
            }
            for (universe, _) in placed
                .iter()
                .filter(|(universe, at)| *at == shard_id && !universes.contains(universe))
            {
                problems.push(json!({
                    "what": "universe_missing", "universeId": universe, "shard": shard_id,
                }));
            }

            let mut missing = Vec::<i32>::new();
            let mut accounts = 0;
            for row in game
                .query(
                    "SELECT id, universe_id, LOWER(BTRIM(username)) AS username FROM users
                     WHERE universe_id > 0",
                    &[],
                )
                .await
                .map_err(|error| format!("shard {shard_id}: {}", text(error)))?
            {
                accounts += 1;
                let (user, name): (i32, String) = (row.get("id"), row.get("username"));
                let entry = entries
                    .get_mut(&row.get::<_, i64>("universe_id"))
                    .and_then(|universe| universe.remove(&user));
                if several && entry.is_none_or(|(_, entered)| entered != name) {
                    missing.push(user);
                }
            }
            let left: Vec<i64> = universes
                .iter()
                .filter(|universe| placed.get(universe) == Some(shard_id))
                .filter_map(|universe| entries.get(universe))
                .flat_map(|universe| universe.values().map(|(id, _)| *id))
                .collect();
            if repair && !missing.is_empty() {
                queued += game
                    .execute(
                        "INSERT INTO directory_sync_queue (user_id)
                         SELECT unnest($1::INTEGER[])
                         ON CONFLICT (user_id) DO UPDATE SET next_attempt_at = now()",
                        &[&missing],
                    )
                    .await
                    .map_err(|error| format!("shard {shard_id}: {}", text(error)))?;
            }
            summary.push(json!({
                "shard": shard_id, "universes": universes.len(), "accounts": accounts,
                "accountsNotInDirectory": missing.len(), "entriesWithoutAccount": left.len(),
            }));
            let differs = !missing.is_empty() || !left.is_empty();
            if differs && !repair {
                problems.push(json!({ "what": "accounts_differ", "shard": shard_id }));
            }
            stale.extend(left);
        }
        if repair && problems.is_empty() && !stale.is_empty() {
            transaction
                .execute(
                    "DELETE FROM directory_email_claims AS claim USING directory_accounts AS account
                     WHERE account.id = ANY($1) AND claim.universe_id = account.universe_id
                       AND claim.user_id = account.user_id",
                    &[&stale],
                )
                .await
                .map_err(text)?;
            transaction
                .execute(
                    "DELETE FROM directory_accounts WHERE id = ANY($1)",
                    &[&stale],
                )
                .await
                .map_err(text)?;
            transaction.commit().await.map_err(text)?;
        }
        Ok(json!({
            "shards": summary,
            "repaired": { "entriesRemoved": if repair && problems.is_empty() { stale.len() } else { 0 }, "accountsQueued": queued },
            "problems": problems,
        }))
    }
}
