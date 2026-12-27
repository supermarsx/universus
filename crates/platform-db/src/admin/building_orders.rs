//! Queue work with the same prices, locks, refunds and limits as a player.
//! Staff audit, idempotency and player notification share this transaction.

use game_economy::Building;
use serde_json::json;

use super::{tell_player, Done, StaffPlace, Work};
use crate::gameplay::{buildings::queue_next_level, site::Site};
use crate::{Database, GameplayCompletionKind, GameplayWriteError, StaffError};

fn refused(error: GameplayWriteError) -> StaffError {
    match error {
        GameplayWriteError::InsufficientResources => StaffError::Conflict("order_stock"),
        GameplayWriteError::Conflict(_) | GameplayWriteError::QueueBusy => {
            StaffError::Conflict("order_unavailable")
        }
        other => other.into(),
    }
}

pub(super) async fn enqueue(
    work: &Work<'_>,
    user_id: i32,
    place: StaffPlace,
    building: &str,
    level: i32,
) -> Result<Done, StaffError> {
    let building = Building::parse(building).map_err(|_| StaffError::Invalid("building"))?;
    let queued = queue_next_level(work.transaction, user_id, place.into(), building, level)
        .await
        .map_err(refused)?;
    let before = json!({"userId":user_id,"building":queued.item_type,"level":level-1});
    let after = json!({"userId":user_id,"planetId":queued.planet_id,"moonId":Site::from(place).moon_id(),"orderId":queued.id,"building":queued.item_type,
        "level":queued.target_level,"status":queued.status,"finishesInSeconds":queued.finishes_in_seconds});
    tell_player(
        work.transaction,
        user_id,
        "building_queued",
        json!({"order":after,"reason":work.reason}),
    )
    .await?;
    Ok(Done::new(before, after))
}

pub(super) async fn cancel(
    work: &Work<'_>,
    user_id: i32,
    place: StaffPlace,
    order_id: i32,
) -> Result<Done, StaffError> {
    let expected = Site::from(place);
    let order = Database::cancel_order_in(
        work.transaction,
        GameplayCompletionKind::Building,
        user_id,
        order_id,
        |site| site == expected,
    )
    .await
    .map_err(refused)?;
    let before = json!({"userId":user_id,"orderId":order.id,"building":order.item_type,
        "planetId":order.planet_id,"moonId":order.moon_id});
    let after = json!({"orderId":order.id,"status":"cancelled",
        "refund":{"metal":order.metal,"crystal":order.crystal,"deuterium":order.deuterium}});
    tell_player(
        work.transaction,
        user_id,
        "building_cancelled",
        json!({"order":before,"result":after,"reason":work.reason}),
    )
    .await?;
    Ok(Done::new(before, after))
}
