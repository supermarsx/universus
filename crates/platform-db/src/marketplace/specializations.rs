use super::*;
use serde_json::{json, Value};

impl Database {
    pub async fn specializations(&self, user: i32) -> MarketResult<Value> {
        let client = self.pool.get().await?;
        let row = client
            .query_opt(
                "SELECT optional_rule(u.universe_id,'gameplay.player_classes') AS personal,
                    optional_rule(u.universe_id,'gameplay.alliance_classes') AS team,
                    u.commander_class, a.alliance_class, a.id, a.founder_id=u.id AS founder
             FROM users u LEFT JOIN alliances a ON a.id=u.alliance_id WHERE u.id=$1",
                &[&user],
            )
            .await?
            .ok_or(MarketError::NotFound("Player"))?;
        let personal: bool = row.get("personal");
        let team: bool = row.get("team");
        let alliance: Option<i32> = row.get("id");
        Ok(json!({
            "playerEnabled":personal, "allianceEnabled":team && alliance.is_some(),
            "founder":row.get::<_,Option<bool>>("founder").unwrap_or(false),
            "player":row.get::<_,Option<String>>("commander_class").filter(|_|personal),
            "alliance":row.get::<_,Option<String>>("alliance_class").filter(|_|team)
        }))
    }

    pub async fn specialize(&self, user: i32, choice: &str) -> MarketResult<()> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let world = universe_of(&tx, user).await?;
        crate::fleet::launch::lock_account(&tx, user, world).await?;
        let sql = match choice {
            "collector" | "general" | "discoverer" =>
                "UPDATE users SET commander_class=$2 WHERE id=$1 AND commander_class IS NULL
                    AND optional_rule(universe_id,'gameplay.player_classes')",
            "trader" | "warrior" | "researcher" =>
                "UPDATE alliances a SET alliance_class=$2 FROM users u
                    WHERE a.id=u.alliance_id AND u.id=$1 AND a.founder_id=u.id
                    AND a.alliance_class IS NULL AND optional_rule(u.universe_id,'gameplay.alliance_classes')",
            _ => return Err(MarketError::Invalid("Unknown class".into())),
        };
        if tx.execute(sql, &[&user, &choice]).await? != 1 {
            return Err(MarketError::Conflict("This class cannot be selected"));
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn auction(&self, user: i32) -> MarketResult<Value> {
        let client = self.pool.get().await?;
        let row = client.query_opt(
            "WITH scope AS (SELECT universe_id, date_trunc('hour', statement_timestamp() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC' + interval '1 hour' AS finish
                 FROM users WHERE id=$1 AND optional_rule(universe_id,'gameplay.auctioneer'))
             SELECT EXTRACT(EPOCH FROM finish)::bigint AS close,
                    COALESCE(split_part(prize.source,':',3)::bigint,0) AS price,
                    COALESCE(prize.user_id=$1,false) AS leading,
                    EXISTS(SELECT 1 FROM gameplay_modifiers m WHERE m.user_id=$1
                      AND m.starts_at=finish-interval '1 hour' AND m.source LIKE 'auction:%'
                      AND m.ends_at>statement_timestamp()) AS won
               FROM scope LEFT JOIN gameplay_modifiers prize ON prize.starts_at=finish
                AND prize.source LIKE 'auction:%' AND split_part(prize.source,':',2)=scope.universe_id::text",
             &[&user]).await?;
        Ok(match row {
            Some(info) => json!({"enabled":true, "close":info.get::<_,i64>("close"),
                "bid":info.get::<_,i64>("price"), "leading":info.get::<_,bool>("leading"),
                "won":info.get::<_,bool>("won")}),
            None => json!({"enabled":false}),
        })
    }

    /// The scheduled prize is also the high bid. Only a strictly higher offer
    /// for the same open round can replace it. A retry can never charge twice.
    pub async fn auction_bid(
        &self,
        user: i32,
        planet: i32,
        close: i64,
        bid: i64,
    ) -> MarketResult<()> {
        if !(1..=9_007_199_254_740_991).contains(&bid) {
            return Err(MarketError::Invalid("Invalid bid".into()));
        }
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let world = universe_of(&tx, user).await?;
        crate::fleet::launch::lock_account(&tx, user, world).await?;
        require_verified(&tx, user).await?;
        require_trading_age(&tx, user).await?;
        lock_planet(&tx, user, planet, None).await?;
        ensure_not_under_attack(&tx, planet).await?;
        tx.query_one(
            "SELECT pg_advisory_xact_lock(hashtextextended('auction:' || $1::bigint::text,0))",
            &[&world],
        )
        .await?;
        let open: bool = tx
            .query_one(
                "SELECT optional_rule($1,'gameplay.auctioneer') AND $2::bigint =
                (floor(extract(epoch from clock_timestamp()) / 3600)::bigint + 1)*3600",
                &[&world, &close],
            )
            .await?
            .get(0);
        if !open {
            return Err(MarketError::Conflict("Auction closed"));
        }
        if let Some(row) = tx
            .query_opt(
                "SELECT id, user_id, split_part(source,':',3)::bigint FROM gameplay_modifiers
             WHERE starts_at=to_timestamp($1::bigint) AND source LIKE 'auction:%'
             AND split_part(source,':',2)=$2::bigint::text FOR UPDATE",
                &[&close, &world],
            )
            .await?
        {
            if row.get::<_, i32>(1) == user || row.get::<_, i64>(2) >= bid {
                return Err(MarketError::Conflict(
                    "Bid already surpassed or already leading",
                ));
            }
            tx.execute(
                "DELETE FROM gameplay_modifiers WHERE id=$1",
                &[&row.get::<_, i64>(0)],
            )
            .await?;
        }
        if tx
            .execute(
                "UPDATE planets SET metal=metal-$3 WHERE id=$1 AND user_id=$2 AND metal>=$3",
                &[&planet, &user, &bid],
            )
            .await?
            != 1
        {
            return Err(MarketError::Conflict("Not enough metal"));
        }
        if tx.execute("INSERT INTO gameplay_modifiers(user_id,source,effect,bonus_percent,starts_at,ends_at)
            SELECT $1,$2,'research_time',20,finish,finish+interval '1 hour'
            FROM (SELECT to_timestamp($3::bigint) AS finish) t WHERE finish>clock_timestamp()",
            &[&user,&format!("auction:{world}:{bid}"),&close]).await? != 1 {
            return Err(MarketError::Conflict("Auction closed"));
        }
        tx.commit().await?;
        Ok(())
    }
}
