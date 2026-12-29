//! Direct transports enforce universe rules at dispatch and at delivery.
mod fleet_support;
use fleet_support::{Player, World};
use platform_db::{FleetLaunchInput, FleetWriteError};

async fn world() -> World {
    let w = World::create().await;
    w.client
        .batch_execute("UPDATE planets SET small_cargo=50")
        .await
        .unwrap();
    for (player, score) in [
        (&w.attacker, 100_i64),
        (&w.defender, 300),
        (&w.outsider, 200),
    ] {
        w.client.execute("INSERT INTO player_scores (user_id,total_score,military_score) VALUES($1,$2,$2)
           ON CONFLICT (user_id) DO UPDATE SET total_score=$2,military_score=$2,military_remainder=0",
           &[&player.user_id,&score]).await.unwrap();
    }
    w.setting("fair_play.transfer_enabled", "true").await;
    w.setting("fair_play.transfer_observe_only", "false").await;
    w
}

fn gift(w: &World, id: &str, sender: &Player, to: &Player, metal: i64) -> FleetLaunchInput {
    let mut order = w.mission(id, "transport", "planet", &[("small_cargo", 1)]);
    order.user_id = sender.id.clone();
    order.origin_planet_id = sender.planet_id.to_string();
    (
        order.target_galaxy,
        order.target_system,
        order.target_position,
    ) = to.coordinates;
    order.cargo_metal = metal;
    order
}

async fn refused(w: &World, order: FleetLaunchInput, reason: &str) {
    for err in [
        w.database.preview_fleet(order.clone()).await.unwrap_err(),
        w.database.launch_fleet(order).await.unwrap_err(),
    ] {
        assert!(
            matches!(&err,FleetWriteError::Invalid(m) if m==reason),
            "{err:?}"
        );
    }
}

async fn arrive(w: &World) {
    w.make_due().await;
    let tick = w.tick().await;
    assert_eq!(tick.failed, 0, "{tick:?}");
    assert_eq!(tick.arrivals, 1, "{tick:?}");
}

#[tokio::test]
async fn transports_use_real_rank_and_only_completed_shipments_count() {
    let w = world().await;
    let push = |id: &str, amount| gift(&w, id, &w.attacker, &w.defender, amount);
    let pull = |id: &str, amount| gift(&w, id, &w.defender, &w.attacker, amount);
    refused(&w, push("deny", 1), "transfer_push").await;
    w.setting("fair_play.transfer_pull_limit", "300").await;
    refused(&w, pull("deny-pull", 301), "transfer_pull").await;
    let order = pull("send", 300);
    let fleet = w.launch(order.clone()).await.unwrap();
    assert_eq!(fleet.id, w.launch(order).await.unwrap().id);
    refused(&w, pull("pending", 1), "transfer_pull").await;
    refused(&w, push("not-credit", 1), "transfer_push").await;
    w.database
        .recall_fleet(&w.defender.id, w.universe_id, &fleet.id)
        .await
        .unwrap();
    assert_eq!(
        w.number("SELECT count(*) FROM fair_play_transfers").await,
        0
    );
    w.launch(pull("resend", 300)).await.unwrap();
    arrive(&w).await;
    let mut payment = push("repay", 0);
    payment.cargo_crystal = 200;
    w.launch(payment).await.unwrap();
    refused(&w, push("duplicate", 1), "transfer_push").await;
    arrive(&w).await;
    assert_eq!(
        w.number("SELECT count(*) FROM fair_play_transfers WHERE outstanding_cents=0")
            .await,
        2
    );
    refused(&w, push("again", 1), "transfer_push").await;
}

#[tokio::test]
async fn loans_require_repayment_before_new_gifts_and_partial_returns_never_refresh_deadlines() {
    let w = world().await;
    w.setting("fair_play.transfer_loan_limit", "300").await;
    let send = |id: &str, amount| gift(&w, id, &w.attacker, &w.defender, amount);
    refused(&w, send("excess", 301), "transfer_push").await;
    w.launch(send("loan", 300)).await.unwrap();
    arrive(&w).await;
    w.client
        .execute(
            "UPDATE fair_play_transfers SET return_by=now()-INTERVAL '1 hour'",
            &[],
        )
        .await
        .unwrap();
    let another = |id: &str| gift(&w, id, &w.defender, &w.outsider, 50);
    refused(&w, another("late"), "transfer_overdue").await;
    for (n, remaining) in [(1, 15000), (2, 0)] {
        let mut pay = gift(&w, &format!("return-{n}"), &w.defender, &w.attacker, 0);
        pay.cargo_deuterium = 50;
        w.launch(pay).await.unwrap();
        arrive(&w).await;
        assert_eq!(
            w.number("SELECT loan_cents FROM fair_play_transfers WHERE direction='push'")
                .await,
            remaining
        );
        if n == 1 {
            refused(&w, another("partial"), "transfer_overdue").await;
        }
    }
    w.launch(another("settled")).await.unwrap();
}

#[tokio::test]
async fn weekly_cap_spans_recipients_and_delivery_rechecks_world_policy() {
    let w = world().await;
    w.setting("fair_play.transfer_weekly_limit", "500").await;
    let send = |id: &str| gift(&w, id, &w.defender, &w.attacker, 400);
    let other = |id: &str| gift(&w, id, &w.defender, &w.outsider, 101);
    w.launch(send("transfer")).await.unwrap();
    refused(&w, other("reserved"), "transfer_weekly").await;
    arrive(&w).await;
    refused(&w, other("net"), "transfer_weekly").await;
    w.client.execute("UPDATE fair_play_transfers SET delivered_at=now()-INTERVAL '8 days',return_by=now()-INTERVAL '7 days'",&[]).await.unwrap();
    let fleet = w.launch(other("outside")).await.unwrap();
    w.client.execute("UPDATE universes SET game_settings=jsonb_build_object('fair_play.transfer_embargo_hours','72')",&[]).await.unwrap();
    refused(&w, send("opening"), "transfer_embargo").await;
    arrive(&w).await;
    let turned = w
        .database
        .fleet_mission_for_user(&w.defender.id, w.universe_id, &fleet.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turned.result["reason"], "transfer_limit");
    assert_eq!(turned.cargo_metal, 101);
    assert_eq!(
        w.number("SELECT count(*) FROM fair_play_transfers").await,
        1
    );
}

#[tokio::test]
async fn observe_only_and_scoped_exemptions_leave_delivery_intact() {
    let w = world().await;
    let order = |id: &str| gift(&w, id, &w.attacker, &w.defender, 7);
    w.setting("fair_play.transfer_observe_only", "true").await;
    w.launch(order("observe")).await.unwrap();
    arrive(&w).await;
    assert_eq!(
        w.number("SELECT count(*) FROM fair_play_transfers WHERE observed='transfer_push' AND loan_cents=0")
            .await,
        1
    );
    w.setting("fair_play.transfer_observe_only", "false").await;
    w.setting(
        "fair_play.exceptions",
        &format!("transfer:{}:2099-12-31", w.attacker.user_id),
    )
    .await;
    w.launch(order("exempt")).await.unwrap();
    arrive(&w).await;
    assert_eq!(
        w.number("SELECT count(*) FROM fair_play_transfers").await,
        1
    );
    w.setting("fair_play.exceptions", "").await;
    refused(&w, order("no-exemption"), "transfer_push").await;
}
