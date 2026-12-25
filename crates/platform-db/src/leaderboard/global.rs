//! A read-only global board. Account numbers are shard-local and never leave
//! this module. Only the directory owner contributes each moving universe.

use std::{cmp::Reverse, collections::BTreeMap, time::SystemTime};

use game_leaderboard::{page_of_rank, ScoreCategory, PAGE_SIZE};

use super::{page_in_range, read_only, text};
use crate::{Database, DbResult, ShardRouter};

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalRankingEntry {
    pub rank: i64,
    pub points: i64,
    pub name: String,
    pub universe_name: String,
}

#[derive(Debug)]
pub struct GlobalRankingPage {
    pub total: i64,
    pub page: i64,
    pub own_rank: Option<i64>,
    pub entries: Vec<GlobalRankingEntry>,
}

impl Database {
    pub async fn global_player_ranking(
        &self,
        router: Option<&ShardRouter>,
        universe_id: i64,
        viewer: i32,
        category: ScoreCategory,
        page: Option<i64>,
    ) -> DbResult<GlobalRankingPage> {
        let mut sources = Vec::new();
        if let Some(router) = router {
            let places = router.directory().pool.get().await.map_err(text)?.query(
                "SELECT universe_id, shard_id FROM directory_universes WHERE NOT closed_for_move", &[]
            ).await.map_err(text)?;
            // Always acquire the pools in the same order.
            let mut owners = BTreeMap::<String, Vec<i64>>::new();
            for row in places {
                owners.entry(row.get(1)).or_default().push(row.get(0));
            }
            for (id, ids) in owners {
                let shard = router.shard(&id).ok_or("missing ranking shard")?;
                shard.admit().await.map_err(text)?;
                sources.push((shard.database(), Some(ids)));
            }
        } else {
            sources.push((self, None));
        }

        let mut clients = Vec::new();
        for (database, _) in &sources {
            clients.push(database.pool.get().await.map_err(text)?);
        }
        let mut snapshots = Vec::new();
        for (client, (_, scope)) in clients.iter_mut().zip(&sources) {
            snapshots.push((read_only(client).await?, scope));
        }

        let board = format!(
            "SELECT ranked.user_id, ranked.universe_id, u.username AS name,
                    world.name AS universe_name, s.{key}_score AS points,
                    s.{key}_reached_at AS reached
             FROM ranked_accounts AS ranked
             JOIN users AS u ON u.id = ranked.user_id
             JOIN player_scores AS s ON s.user_id = ranked.user_id
             JOIN universes AS world ON world.id = ranked.universe_id
             WHERE world.state = 'online' AND world.id > 0
               AND ($1::BIGINT[] IS NULL OR ranked.universe_id = ANY($1))",
            key = category.key()
        );
        let (home, scope) = snapshots
            .iter()
            .find(|(_, ids)| ids.as_ref().is_none_or(|ids| ids.contains(&universe_id)))
            .ok_or("missing ranking universe")?;
        let anchor = home.query_opt(
            &format!("SELECT points, reached FROM ({board}) b WHERE user_id = $2 AND universe_id = $3"),
            &[scope, &viewer, &universe_id],
        ).await.map_err(text)?;
        let points = anchor.as_ref().map(|r| r.get::<_, i64>(0));
        let reached = anchor.as_ref().map(|r| r.get::<_, SystemTime>(1));
        let summary = format!(
            "SELECT COUNT(*), COUNT(*) FILTER (WHERE points > $2 OR
             (points = $2 AND (reached, user_id, universe_id) < ($3::TIMESTAMPTZ, $4::INTEGER, $5::BIGINT)))
             FROM ({board}) b"
        );
        let mut total = 0i64;
        let mut ahead = 0i64;
        for (tx, scope) in &snapshots {
            let counts = tx
                .query_one(&summary, &[scope, &points, &reached, &viewer, &universe_id])
                .await
                .map_err(text)?;
            total += counts.get::<_, i64>(0);
            ahead += counts.get::<_, i64>(1);
        }
        let own_rank = points.map(|_| ahead + 1);
        let page = page_in_range(page)
            .or_else(|| own_rank.map(|rank| page_of_rank(rank, PAGE_SIZE)))
            .unwrap_or(1);
        let skip = (page - 1) * PAGE_SIZE;
        let mut result = GlobalRankingPage {
            total,
            page,
            own_rank,
            entries: Vec::new(),
        };
        if skip >= total {
            return Ok(result);
        }

        // PostgreSQL can skip directly for one database. For several, merge
        // sorted streams with bounded buffers even on the last page.
        let offset = if snapshots.len() == 1 { skip } else { 0 };
        let ordered =
            format!("{board} ORDER BY points DESC, reached, user_id, universe_id OFFSET $2");
        const BATCH: i32 = 128;
        let mut streams = Vec::new();
        for (tx, scope) in &snapshots {
            let portal = tx
                .bind(ordered.as_str(), &[scope, &offset])
                .await
                .map_err(text)?;
            let rows = tx.query_portal(&portal, BATCH).await.map_err(text)?;
            streams.push((portal, rows.into_iter().peekable()));
        }
        let last = (skip + PAGE_SIZE).min(total);
        for rank in offset + 1..=last {
            let (_, index) = streams
                .iter_mut()
                .enumerate()
                .filter_map(|(i, (_, rows))| {
                    let row = rows.peek()?;
                    Some((
                        (
                            Reverse(row.get::<_, i64>("points")),
                            row.get::<_, SystemTime>("reached"),
                            row.get::<_, i32>("user_id"),
                            row.get::<_, i64>("universe_id"),
                        ),
                        i,
                    ))
                })
                .min()
                .ok_or("incomplete global ranking")?;
            let (portal, rows) = &mut streams[index];
            let row = rows.next().ok_or("missing ranking entry")?;
            if rank > skip {
                result.entries.push(GlobalRankingEntry {
                    rank,
                    name: row.get("name"),
                    universe_name: row.get("universe_name"),
                    points: row.get("points"),
                });
            }
            if rank < last && rows.peek().is_none() {
                *rows = snapshots[index]
                    .0
                    .query_portal(portal, BATCH)
                    .await
                    .map_err(text)?
                    .into_iter()
                    .peekable();
            }
        }
        Ok(result)
    }
}
