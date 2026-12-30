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

async fn attack(world: &World, command: &str) -> String {
    world
        .launch(world.mission(command, "attack", "planet", &[("light_fighter", 1)]))
        .await
        .unwrap()
        .id
}

#[tokio::test]
async fn immediate_start_waits_for_combat_and_honours_the_original_return() {
    let world = World::create().await;
    let db = &world.database;
    let user = &world.defender;
    world
        .stock(world.attacker.planet_id, "light_fighter = 10")
        .await;
    let fleet = attack(&world, "raid").await;
    let warning = db.gameplay_vacation(&user.id).await.unwrap();
    assert_eq!(
        (warning.attack_window_minutes, warning.max_pending_minutes),
        (60, 360)
    );
    assert!(warning.incoming_attack && !warning.active && warning.pending_until.is_none());
    let end = now(&world).await + MINIMUM + 24 * 3600;
    let pending = db
        .gameplay_start_vacation_until(&user.id, Some(end))
        .await
        .unwrap();
    let start = pending.scheduled_start_at.unwrap();
    assert_eq!(pending.pending_until, Some(start + 6 * 3600));
    assert_eq!(pending.pending_reason, Some("incoming_attack"));
    assert!(pending.schedule_blocked && !pending.active);
    assert_eq!(db.gameplay_start_vacation(&user.id).await.unwrap(), pending);
    world.make_due().await;
    set_due(&world, user.user_id, start, Some(end)).await;
    assert_eq!(db.process_due_vacations(1).await.unwrap(), 0);
    assert_eq!(world.tick().await.arrivals, 1);
    assert!(world.fleet(&fleet).await.arrival_resolved_at_unix.is_some());
    set_due(&world, user.user_id, start, Some(end)).await;
    assert_eq!(db.process_due_vacations(1).await.unwrap(), 1);
    let active = db.gameplay_vacation(&user.id).await.unwrap();
    assert!(active.active && !active.schedule_blocked && !active.incoming_attack);
    assert_eq!(active.scheduled_end_at, Some(end));
    assert_eq!(active.pending_until, None);
    assert_eq!(active.pending_reason, None);
}

#[tokio::test]
async fn scheduled_wait_uses_universe_rules_is_cancellable_and_has_a_fixed_cap() {
    let world = World::create().await;
    let db = &world.database;
    let user = &world.defender;
    world
        .stock(world.attacker.planet_id, "light_fighter = 10")
        .await;
    attack(&world, "one").await;
    world.setting("vacation.attack_window_minutes", "0").await;
    assert!(
        !db.gameplay_vacation(&user.id)
            .await
            .unwrap()
            .incoming_attack
    );
    world
        .client
        .execute(
            r#"UPDATE universes SET game_settings = game_settings ||
            '{"vacation.attack_window_minutes":"120","vacation.max_pending_minutes":"45"}'::jsonb
            WHERE id = $1"#,
            &[&world.universe_id],
        )
        .await
        .unwrap();
    let start = now(&world).await - 5;
    db.gameplay_schedule_vacation(&user.id, Some(start + 500), None)
        .await
        .unwrap();
    set_due(&world, user.user_id, start, None).await;
    assert_eq!(db.process_due_vacations(1).await.unwrap(), 0);
    let waiting = db.gameplay_vacation(&user.id).await.unwrap();
    assert_eq!(
        (waiting.attack_window_minutes, waiting.max_pending_minutes),
        (120, 45)
    );
    let until = waiting.pending_until.unwrap();
    assert!((now(&world).await + 45 * 60 - until).abs() <= 5);
    let cancelled = db
        .gameplay_schedule_vacation(&user.id, None, None)
        .await
        .unwrap();
    assert!(cancelled.pending_until.is_none() && !cancelled.schedule_blocked);
    assert_eq!(db.process_due_vacations(1).await.unwrap(), 0);
    // A scheduled attack delay must not shorten protection or silently change the return.
    set_due(&world, user.user_id, start, Some(start + MINIMUM)).await;
    assert_eq!(db.process_due_vacations(1).await.unwrap(), 1);
    let missed = db.gameplay_vacation(&user.id).await.unwrap();
    assert!(missed.schedule_blocked && !missed.active && missed.scheduled_start_at.is_none());
    set_due(&world, user.user_id, start, None).await;
    assert_eq!(db.process_due_vacations(1).await.unwrap(), 0);
    // Advance the wait without sleeping. A new attack cannot move this cutoff.
    world
        .client
        .execute(
            "UPDATE users SET vacation_pending_until = to_timestamp($2::BIGINT)
        WHERE id = $1",
            &[&user.user_id, &(start + 90)],
        )
        .await
        .unwrap();
    attack(&world, "two").await;
    set_due(&world, user.user_id, start, None).await;
    assert_eq!(db.process_due_vacations(1).await.unwrap(), 0);
    assert_eq!(
        db.gameplay_vacation(&user.id).await.unwrap().pending_until,
        Some(start + 90)
    );
    world
        .client
        .execute(
            "UPDATE users SET vacation_pending_until = now() - INTERVAL '1 second'
        WHERE id = $1",
            &[&user.user_id],
        )
        .await
        .unwrap();
    set_due(&world, user.user_id, start, None).await;
    assert_eq!(db.process_due_vacations(1).await.unwrap(), 1);
    let active = db.gameplay_vacation(&user.id).await.unwrap();
    assert!(active.active && active.pending_until.is_none());
}

#[tokio::test]
async fn distant_raids_and_friendly_deliveries_do_not_hold_up_protection() {
    let world = World::create().await;
    world
        .stock(
            world.attacker.planet_id,
            "light_fighter = 1, small_cargo = 1",
        )
        .await;
    let mut slow = world.mission("slow", "attack", "planet", &[("light_fighter", 1)]);
    slow.speed_percent = 10;
    let raid = world.launch(slow).await.unwrap();
    assert!(raid.duration_seconds > 3600);
    world.setting("fleet.speed_multiplier", "10").await;
    let delivery = world
        .launch(world.mission("goods", "transport", "planet", &[("small_cargo", 1)]))
        .await
        .unwrap();
    assert!(delivery.duration_seconds < 3600);
    let status = world
        .database
        .gameplay_start_vacation(&world.defender.id)
        .await
        .unwrap();
    assert!(status.active && !status.incoming_attack && status.pending_until.is_none());
}

#[tokio::test]
async fn vacation_policy_cancels_starts_but_preserves_active_returns() {
    let world = World::create().await;
    let db = &world.database;
    let id = &world.attacker.id;
    let other = &world.defender.id;
    let future = now(&world).await + 600;
    let end = future + MINIMUM;
    assert!(db.gameplay_vacation(id).await.unwrap().enabled);
    db.gameplay_schedule_vacation(id, Some(future), Some(end))
        .await
        .unwrap();
    db.gameplay_start_vacation_until(other, Some(end))
        .await
        .unwrap();
    world.setting("vacation.enabled", "false").await;
    let off = db.gameplay_vacation(id).await.unwrap();
    assert!(!off.enabled && off.scheduled_start_at.is_none() && off.scheduled_end_at.is_none());
    let active = db.gameplay_vacation(other).await.unwrap();
    assert!(!active.enabled && active.active && active.scheduled_end_at == Some(end));
    db.gameplay_schedule_vacation(other, None, Some(end + 100))
        .await
        .unwrap();
    assert_eq!(
        db.gameplay_start_vacation(id).await,
        Err(platform_db::GameplayVacationError::Disabled)
    );
    assert_eq!(
        db.gameplay_schedule_vacation(id, Some(future), None).await,
        Err(platform_db::GameplayVacationError::Disabled)
    );
    assert_eq!(
        db.gameplay_schedule_vacation(id, None, None).await.unwrap(),
        off
    );
    // Catch stale work from before the disable even if restored by an old worker.
    set_due(&world, world.attacker.user_id, now(&world).await - 1, None).await;
    assert_eq!(db.process_due_vacations(1).await.unwrap(), 1);
    assert_eq!(db.gameplay_vacation(id).await.unwrap(), off);
    world
        .client
        .execute(
            "UPDATE users SET vacation_started_at=now()-INTERVAL '3 days' WHERE id=$1",
            &[&world.defender.user_id],
        )
        .await
        .unwrap();
    assert!(!db.gameplay_end_vacation(other).await.unwrap().active);
    world.client.execute("UPDATE universes SET game_settings=jsonb_set(game_settings,'{vacation.enabled}','true') WHERE id=$1",&[&world.universe_id]).await.unwrap();
    assert_eq!(
        db.get_universe(world.universe_id)
            .await
            .unwrap()
            .unwrap()
            .public_rules["vacation.enabled"],
        true
    );
    db.gameplay_schedule_vacation(id, Some(future), None)
        .await
        .unwrap();
    world
        .client
        .execute(
            "UPDATE universes SET game_settings=game_settings-'vacation.enabled' WHERE id=$1",
            &[&world.universe_id],
        )
        .await
        .unwrap();
    assert_eq!(db.gameplay_vacation(id).await.unwrap(), off);
    world.setting("vacation.enabled", "true").await;
    let restored = db.gameplay_vacation(id).await.unwrap();
    assert!(restored.enabled && restored.scheduled_start_at.is_none());
}
