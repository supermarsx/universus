//! Player action limits use the owner's universe and the database clock.
//! Called under the account lock after recognizing any completed command.
use tokio_postgres::Transaction;

pub(crate) const TRADE: &str = "access.trade_min_age_hours";
pub(crate) const CHAT: &str = "access.chat_min_age_hours";
pub(crate) const ATTACK: &str = "access.attack_min_age_hours";

pub(crate) async fn wait(
    transaction: &Transaction<'_>,
    user_id: i32,
    key: &'static str,
) -> Result<Option<i64>, tokio_postgres::Error> {
    let row = transaction
        .query_one(
            "WITH rule AS (
                SELECT player.created_at,
                       COALESCE(world.game_settings ->> setting.parameter_key,
                                setting.current_value)::NUMERIC::INTEGER AS hours
                FROM users AS player
                JOIN universes AS world ON world.id = player.universe_id
                JOIN config_parameters AS setting ON setting.parameter_key = $2
                WHERE player.id = $1
             )
             SELECT CASE WHEN hours > 0 THEN
                CEIL(EXTRACT(EPOCH FROM (COALESCE(created_at, statement_timestamp())
                     + make_interval(hours => hours) - statement_timestamp())))::BIGINT
             END FROM rule",
            &[&user_id, &key],
        )
        .await?;
    Ok(row.get::<_, Option<i64>>(0).filter(|seconds| *seconds > 0))
}
