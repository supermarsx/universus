//! One market snapshot per player. Closed listings never leave the database.

use super::{universe_of, Cached, Database, MarketResult, MarketSettings, Resource};

/// Prices use the same normalized basis as a listing (1,000 at 3:2:1).
/// Both quantities are in units of the offered resource. Demand comes from
/// listings in the opposite direction. Neither includes the player's own asks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarketPairStats {
    pub offered_resource: String,
    pub wanted_resource: String,
    pub fee_percent_milli: i64,
    pub ratio_factor_milli: i64,
    pub supply: i64,
    pub demand: i64,
    pub open_count: i64,
    pub ask_milli: Option<i64>,
    pub recent_trades: i64,
    pub recent_price_milli: Option<i64>,
    pub previous_trades: i64,
    pub previous_price_milli: Option<i64>,
    pub own_sales: i64,
    pub own_expired: i64,
    pub own_cancelled: i64,
}

impl Database {
    /// All six directions, including empty markets. Compare the last 24 hours
    /// with the preceding 24 hours. Seller feedback spans seven days.
    pub async fn market_intelligence(&self, user_id: i32) -> MarketResult<Vec<MarketPairStats>> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let universe = universe_of(&tx, user_id).await?;
        let settings = MarketSettings::load(&tx, universe).await?;
        let resources = Resource::ALL.map(Resource::as_str);
        let rows = tx
            .query(SNAPSHOT, &[&user_id, &universe, &&resources[..]])
            .await?;
        tx.commit().await?;
        Ok(rows
            .iter()
            .map(|row| MarketPairStats {
                offered_resource: row.get("offered"),
                wanted_resource: row.get("wanted"),
                fee_percent_milli: settings.fee_percent_milli,
                ratio_factor_milli: settings.ratio_factor_milli,
                supply: row.get("supply"),
                demand: row.get("demand"),
                open_count: row.get("open_count"),
                ask_milli: row.get("ask"),
                recent_trades: row.get("recent_trades"),
                recent_price_milli: row.get("recent_price"),
                previous_trades: row.get("previous_trades"),
                previous_price_milli: row.get("previous_price"),
                own_sales: row.get("sales"),
                own_expired: row.get("expired"),
                own_cancelled: row.get("cancelled"),
            })
            .collect())
    }
}

// Limit each time window independently so a busy day cannot displace the
// previous day's sample. Suppress both count and price on thin markets.
const SNAPSHOT: &str = "
WITH book AS (
    SELECT l.offered_resource, l.wanted_resource,
           sum(l.offered_amount)::bigint AS supply, sum(l.wanted_amount)::bigint AS demand,
           count(*) AS listings, avg(l.price_milli)::bigint AS ask
    FROM (
        SELECT id FROM market_open_listings($1, NULL, NULL, NULL, NULL) AS visible(id)
        ORDER BY id DESC LIMIT 2048
    ) visible
    JOIN market_listings l ON l.id = visible.id
    WHERE l.seller_id <> $1 AND l.universe_id = $2
    GROUP BY l.offered_resource, l.wanted_resource
), trades AS (
    SELECT period.recent, l.offered_resource, l.wanted_resource,
           count(*) AS trades, avg(l.price_milli)::bigint AS price
    FROM (VALUES (true, now()), (false, now() - interval '24 hours')) AS period(recent, finish)
    CROSS JOIN LATERAL (
        SELECT offered_resource, wanted_resource, price_milli, seller_id, buyer_id
        FROM market_listings
        WHERE universe_id = $2 AND accepted_at >= period.finish - interval '24 hours'
          AND accepted_at < period.finish
        ORDER BY accepted_at DESC, id DESC LIMIT 2048
    ) l
    GROUP BY period.recent, l.offered_resource, l.wanted_resource
    HAVING count(DISTINCT l.seller_id) >= 3 AND count(DISTINCT l.buyer_id) >= 3
), feedback AS (
    SELECT offered_resource, wanted_resource,
           count(*) FILTER (WHERE status IN ('completed','under_way')) AS sales,
           count(*) FILTER (WHERE status = 'expired') AS expired,
           count(*) FILTER (WHERE status = 'cancelled') AS cancelled
    FROM (
        SELECT offered_resource, wanted_resource, status, accepted_at, ended_at
        FROM market_listings WHERE seller_id = $1 AND universe_id = $2
        ORDER BY id DESC LIMIT 256
    ) own
    WHERE coalesce(accepted_at, ended_at) >= now() - interval '168 hours'
    GROUP BY offered_resource, wanted_resource
)
SELECT offered, wanted, coalesce(b.supply,0) AS supply, coalesce(d.demand,0) AS demand,
       coalesce(b.listings,0) AS open_count, b.ask,
       coalesce(r.trades,0) AS recent_trades, r.price AS recent_price,
       coalesce(p.trades,0) AS previous_trades, p.price AS previous_price,
       coalesce(f.sales,0) AS sales, coalesce(f.expired,0) AS expired,
       coalesce(f.cancelled,0) AS cancelled
FROM unnest($3::text[]) AS a(offered) CROSS JOIN unnest($3::text[]) AS z(wanted)
LEFT JOIN book b ON b.offered_resource = offered AND b.wanted_resource = wanted
LEFT JOIN book d ON d.offered_resource = wanted AND d.wanted_resource = offered
LEFT JOIN trades r ON r.recent AND r.offered_resource = offered AND r.wanted_resource = wanted
LEFT JOIN trades p ON NOT p.recent AND p.offered_resource = offered AND p.wanted_resource = wanted
LEFT JOIN feedback f ON f.offered_resource = offered AND f.wanted_resource = wanted
WHERE offered <> wanted ORDER BY offered, wanted";

#[cfg(test)]
mod tests {
    use crate::{AccountCreateInput, Database};
    use platform_testkit::TestDatabase;

    #[tokio::test]
    async fn visible_book_private_feedback_and_anonymous_trade_windows() {
        let db = TestDatabase::create().await;
        let client = db.client().await;
        let database = Database::from_database_url(&db.connection_url()).unwrap();
        let mut ids = Vec::new();
        for name in ["Alice", "Boris", "Clara"] {
            let account = database
                .register_account_with_starting_state(AccountCreateInput {
                    username: name.to_string(),
                    email: format!("{name}@example.test"),
                    password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
                })
                .await
                .unwrap();
            ids.push(account.id.parse::<i32>().unwrap());
        }
        let viewer = ids[0];
        client
            .execute(
                "INSERT INTO market_listings (universe_id,seller_id,command_id,
              offered_resource,offered_amount,wanted_resource,wanted_amount,
              fee_amount,fuel_reserved,small_cargo,large_cargo,expires_at,price_milli,
              status,ended_at)
             SELECT u.universe_id,u.id,k,CASE WHEN k='bid' THEN 'crystal' ELSE 'metal' END,
                    300, CASE WHEN k='bid' THEN 'metal' ELSE 'crystal' END,
                    200,30,1,1,0,now()+interval '1 hour',1000,
                    CASE WHEN k IN ('expired','cancelled') THEN k ELSE 'open' END,
                    CASE WHEN k IN ('expired','cancelled') THEN now() END
             FROM users u CROSS JOIN (VALUES ('ask'),('bid'),('expired'),('cancelled')) t(k)
             WHERE u.id = ANY($1::int[])",
                &[&ids],
            )
            .await
            .unwrap();
        client
            .execute(
                "UPDATE users SET vacation_mode=true WHERE id=$1",
                &[&ids[2]],
            )
            .await
            .unwrap();
        client
            .execute(
                "INSERT INTO market_listings (universe_id,seller_id,command_id,
              offered_resource,offered_amount,wanted_resource,wanted_amount,
              fee_amount,fuel_reserved,small_cargo,large_cargo,created_at,expires_at,price_milli,
              status,accepted_at,buyer_id)
             SELECT u.universe_id,u.id,'sold-'||hours,'metal',300,'crystal',200,
                    30,1,1,0,now()-interval '4 days',now()+interval '1 hour',price,
                    'under_way',now()-hours*interval '1 hour',($1::int[])[i%3+1]
             FROM generate_series(1,3) AS s(i) JOIN users u ON u.id=($1::int[])[i]
             CROSS JOIN (VALUES (1,1100),(25,900),(52,850)) t(hours,price)",
                &[&ids],
            )
            .await
            .unwrap();

        let stats = database.market_intelligence(viewer).await.unwrap();
        assert_eq!(stats.len(), 6);
        let pair = stats
            .iter()
            .find(|p| p.offered_resource == "metal" && p.wanted_resource == "crystal")
            .unwrap();
        assert_eq!(
            (pair.supply, pair.demand, pair.open_count, pair.ask_milli),
            (300, 200, 1, Some(1000))
        );
        assert_eq!(
            (pair.own_sales, pair.own_expired, pair.own_cancelled),
            (3, 1, 1)
        );
        assert_eq!(
            (pair.recent_trades, pair.recent_price_milli),
            (3, Some(1100))
        );
        assert_eq!(
            (pair.previous_trades, pair.previous_price_milli),
            (3, Some(900))
        );

        client
            .execute(
                "DELETE FROM market_listings WHERE seller_id=$1 AND command_id='sold-1'",
                &[&viewer],
            )
            .await
            .unwrap();
        let stats = database.market_intelligence(viewer).await.unwrap();
        assert!(stats
            .iter()
            .all(|p| p.recent_price_milli.is_none() && p.recent_trades == 0));
    }
}
