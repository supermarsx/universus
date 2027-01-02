use super::*;
use crate::bots::MAY_PLAY;

impl Database {
    /// Change the payment on an existing bot offer. The listing id is the
    /// buyer's quote token, so every change consumes that id exactly once.
    pub async fn reprice_bot_market_listing(
        &self,
        user_id: i32,
        listing_id: i64,
        wanted_amount: i64,
        command_id: &str,
    ) -> MarketResult<MarketListingRow> {
        check_command(command_id)?;
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let universe_id = universe_of(&tx, user_id).await?;
        let listing = lock_listing(&tx, listing_id, universe_id).await?;
        if listing.seller_id != user_id {
            return Err(MarketError::Forbidden("This is not your listing"));
        }
        if listing.status != "open" || listing.expired {
            return Err(MarketError::Gone);
        }
        let planet_id = listing.planet_id.ok_or(MarketError::Gone)?;
        let site = delivery_site(user_id, universe_id, planet_id);
        let account = lock_launch_account(&tx, &site).await?;
        // Take the ordinary universe play lock and reject announced merges.
        load_fleet_server_config(&tx, universe_id).await?;
        // The worker already holds the bot row on its turn connection.
        // Read the current controls without attempting to lock it again.
        let guard = tx
            .query_opt(
                &format!(
                    "SELECT seconds_left(COALESCE(listing.repriced_at, listing.created_at), 1800) AS wait
                     FROM market_listings listing
                     JOIN users account ON account.id = listing.seller_id
                     JOIN bots bot ON bot.user_id = account.id
                     JOIN universes universe ON universe.id = account.universe_id
                     WHERE listing.id = $1 AND account.is_bot AND bot.state = 'active'
                       AND COALESCE(bot.capabilities->>'trade', 'true') = 'true'
                       AND {MAY_PLAY}"
                ),
                &[&listing_id],
            )
            .await?
            .ok_or(MarketError::Forbidden("This bot cannot trade"))?;
        require_verified(&tx, user_id).await?;
        require_trading_age(&tx, user_id).await?;
        let retry_after_seconds: i64 = guard.get("wait");
        if retry_after_seconds > 0 {
            return Err(MarketError::RateLimited {
                retry_after_seconds,
            });
        }
        if listing.wanted_amount == wanted_amount {
            return Err(MarketError::Conflict("The asking price is unchanged"));
        }
        let terms = Terms {
            offered: listing.offered,
            offered_amount: listing.offered_amount,
            wanted: listing.wanted,
            wanted_amount,
        };
        let settings = MarketSettings::load(&tx, universe_id).await?;
        terms
            .check(settings.ratio_factor_milli)
            .map_err(|error| MarketError::Invalid(error.to_string()))?;
        lock_source_location(&tx, &site, &account).await?;
        ensure_not_under_attack(&tx, planet_id).await?;

        // Preserve the original posting time for hourly limits and expiry.
        // The same row continues to hold all escrow, including fee and fuel.
        let updated = tx
            .query_opt(
                "UPDATE market_listings
                 SET id = DEFAULT, wanted_amount = $2, price_milli = $3,
                     original_wanted_amount = COALESCE(original_wanted_amount, wanted_amount),
                     repriced_at = clock_timestamp(), reprice_command_id = $4
                 WHERE id = $1 AND status = 'open' AND expires_at > clock_timestamp()
                 RETURNING id",
                &[
                    &listing_id,
                    &wanted_amount,
                    &terms.price_milli(),
                    &command_id,
                ],
            )
            .await?
            .ok_or(MarketError::Gone)?;
        let result = read_listing(&tx, updated.get("id")).await?;
        tx.commit().await?;
        Ok(result)
    }
}
