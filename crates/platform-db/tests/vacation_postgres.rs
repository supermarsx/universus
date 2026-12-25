//! Scheduled starts and returns share the normal vacation guards.
mod fleet_support;

use fleet_support::World;
use platform_db::GameplayVacationError::InvalidSchedule;

const MINIMUM: i64 = 48 * 3600;

async fn now(world: &World) -> i64 {
    world
        .client
        .query_one("SELECT FLOOR(EXTRACT(EPOCH FROM now()))::BIGINT", &[])
        .await
        .unwrap()
        .get(0)
}

async fn set_due(world: &World, id: i32, start: i64, end: Option<i64>) {
    world
        .client
        .execute(
            "UPDATE users SET vacation_scheduled_start_at = to_timestamp($2::BIGINT),
         vacation_scheduled_end_at = to_timestamp($3::BIGINT),
         vacation_schedule_retry_at = NULL WHERE id = $1",
            &[&id, &start, &end],
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn plans_are_replaceable_and_invalid_changes_are_atomic() {
    let world = World::create().await;
    let db = &world.database;
    let id = &world.attacker.id;
    let start = now(&world).await + 3600;
    let end = start + MINIMUM;
    let plan = db
        .gameplay_schedule_vacation(id, Some(start), Some(end))
        .await
        .unwrap();
    assert!(!plan.active && !plan.schedule_blocked);
    assert_eq!(
        (plan.scheduled_start_at, plan.scheduled_end_at),
        (Some(start), Some(end))
    );
    assert_eq!(db.process_due_vacations(5).await.unwrap(), 0);
    for (from, until) in [
        (Some(start), Some(end - 1)),
        (Some(1), None),
        (None, Some(end)),
        (Some(i64::MAX), None),
        (Some(start), Some(i64::MAX)),
    ] {
        assert_eq!(
            db.gameplay_schedule_vacation(id, from, until).await,
            Err(InvalidSchedule)
        );
    }
    assert_eq!(
        db.gameplay_start_vacation_until(id, Some(start)).await,
        Err(InvalidSchedule)
    );
    assert_eq!(
        world.db.database().gameplay_vacation(id).await.unwrap(),
        plan
    );
    let clear = db.gameplay_schedule_vacation(id, None, None).await.unwrap();
    assert_eq!(
        (clear.scheduled_start_at, clear.scheduled_end_at),
        (None, None)
    );
    db.gameplay_schedule_vacation(id, Some(start), None)
        .await
        .unwrap();
    let active = db
        .gameplay_start_vacation_until(id, Some(end))
        .await
        .unwrap();
    assert!(active.active);
    assert_eq!(
        (active.scheduled_start_at, active.scheduled_end_at),
        (None, Some(end))
    );
    assert_eq!(
        db.gameplay_schedule_vacation(id, Some(start), None).await,
        Err(InvalidSchedule)
    );
    let earliest = active.earliest_end_at.unwrap();
    assert_eq!(
        db.gameplay_schedule_vacation(id, None, Some(earliest - 1))
            .await,
        Err(InvalidSchedule)
    );
    let open = db.gameplay_schedule_vacation(id, None, None).await.unwrap();
    assert!(open.active && open.scheduled_end_at.is_none());
    db.gameplay_schedule_vacation(id, None, Some(earliest))
        .await
        .unwrap();
    world
        .client
        .execute(
            "UPDATE users SET vacation_started_at = now() - INTERVAL '3 days' WHERE id = $1",
            &[&world.attacker.user_id],
        )
        .await
        .unwrap();
    assert_eq!(db.gameplay_end_vacation(id).await.unwrap(), clear);
}

#[tokio::test]
async fn one_worker_starts_and_one_ends_even_when_a_tick_is_late() {
    let world = World::create().await;
    let db = &world.database;
    let other = world.db.database();
    let user = &world.attacker;
    let start = now(&world).await - 5;
    set_due(&world, user.user_id, start, Some(start + MINIMUM)).await;
    assert_eq!(db.process_due_vacations(0).await.unwrap(), 0);
    let (a, b) = tokio::join!(db.process_due_vacations(4), other.process_due_vacations(4));
    assert_eq!(a.unwrap() + b.unwrap(), 1);
    let active = db.gameplay_vacation(&user.id).await.unwrap();
    assert!(active.active && !active.schedule_blocked && active.scheduled_start_at.is_none());
    assert_eq!(active.scheduled_end_at, active.earliest_end_at);
    assert!(active.scheduled_end_at.unwrap() > start + MINIMUM);
    world
        .client
        .execute(
            "UPDATE users SET vacation_started_at = now() - INTERVAL '3 days',
            vacation_scheduled_end_at = date_trunc('second', now()) - INTERVAL '1 minute',
            is_banned = TRUE WHERE id = $1",
            &[&user.user_id],
        )
        .await
        .unwrap();
    assert_eq!(db.process_due_vacations(4).await.unwrap(), 0);
    assert!(db.gameplay_vacation(&user.id).await.unwrap().active);
    world
        .client
        .execute(
            "UPDATE users SET is_banned = FALSE WHERE id = $1",
            &[&user.user_id],
        )
        .await
        .unwrap();
    let (a, b) = tokio::join!(db.process_due_vacations(4), other.process_due_vacations(4));
    assert_eq!(a.unwrap() + b.unwrap(), 1);
    let back = db.gameplay_vacation(&user.id).await.unwrap();
    assert!(!back.active && !back.schedule_blocked);
    assert_eq!(
        (
            back.started_at,
            back.scheduled_start_at,
            back.scheduled_end_at
        ),
        (None, None, None)
    );
    let late = start - 120;
    set_due(&world, user.user_id, late, Some(late + MINIMUM)).await;
    assert_eq!(db.process_due_vacations(1).await.unwrap(), 1);
    let missed = db.gameplay_vacation(&user.id).await.unwrap();
    assert!(missed.schedule_blocked && !missed.active && missed.scheduled_start_at.is_none());
}

#[tokio::test]
async fn a_fleet_defers_or_misses_the_start_without_starving_other_players() {
    let world = World::create().await;
    let db = &world.database;
    let user = &world.attacker;
    let start = now(&world).await - 10;
    let end = start + MINIMUM + 3600;
    db.gameplay_schedule_vacation(&user.id, Some(start + 600), Some(end))
        .await
        .unwrap();
    world.stock(user.planet_id, "light_fighter = 10").await;
    world
        .launch(world.mission("a", "attack", "planet", &[("light_fighter", 1)]))
        .await
        .unwrap();
    set_due(&world, user.user_id, start, Some(end)).await;
    set_due(&world, world.outsider.user_id, start + 1, None).await;
    assert_eq!(db.process_due_vacations(1).await.unwrap(), 0);
    let blocked = db.gameplay_vacation(&user.id).await.unwrap();
    assert!(blocked.schedule_blocked && !blocked.active);
    assert_eq!(blocked.scheduled_start_at, Some(start));
    assert_eq!(db.process_due_vacations(1).await.unwrap(), 1);
    assert!(
        db.gameplay_vacation(&world.outsider.id)
            .await
            .unwrap()
            .active
    );
    set_due(&world, user.user_id, start, Some(start + MINIMUM)).await;
    assert_eq!(db.process_due_vacations(1).await.unwrap(), 1);
    let missed = db.gameplay_vacation(&user.id).await.unwrap();
    assert!(missed.schedule_blocked && !missed.active);
    assert_eq!(
        (missed.scheduled_start_at, missed.scheduled_end_at),
        (None, None)
    );
    assert!(
        !db.gameplay_schedule_vacation(&user.id, None, None)
            .await
            .unwrap()
            .schedule_blocked
    );
    set_due(&world, user.user_id, start, Some(end)).await;
    assert_eq!(db.process_due_vacations(1).await.unwrap(), 0);
    world.make_due().await;
    world.tick().await;
    world.make_due().await;
    world.tick().await;
    set_due(&world, user.user_id, start, Some(end)).await;
    assert_eq!(db.process_due_vacations(1).await.unwrap(), 1);
    let away = db.gameplay_vacation(&user.id).await.unwrap();
    assert!(away.active && !away.schedule_blocked);
    assert_eq!(away.scheduled_end_at, Some(end));
}
