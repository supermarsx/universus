//! Many hands on the same thing at the same moment. What the game answers is
//! not judged here: the books tell afterwards whether anything was doubled.

use std::sync::Arc;

use futures_util::future::join_all;
use reqwest::Method;
use serde_json::{json, Value};

use crate::game::Game;
use crate::player::{
    accept, as_text, chance, checkout, flight, neighbour, notice, number, offer, own_fleets,
    unix_now,
};

const FLEET: &str = "/data/fleet/fleetId";

pub async fn race(game: &Arc<Game>, who: usize) {
    match number(0, 8) {
        0 => one_stock(game, who).await,
        1 => one_listing(game, who).await,
        2 => one_group_of_ships(game, who).await,
        3 => one_recall(game, who).await,
        4 => one_treasury(game, who).await,
        5 => one_gate(game, who).await,
        6 => one_dock(game, who).await,
        7 => one_wallet(game, who).await,
        _ => one_payment(game, who).await,
    }
}

/// Everything of a planet, spent by six orders at once.
async fn one_stock(game: &Arc<Game>, who: usize) {
    let site = game.site_of(who).clone();
    let answer = game
        .read("read planet", who, &format!("/api/planets/{}", site.id))
        .await;
    let metal = answer
        .body
        .pointer("/data/resources/metal")
        .and_then(Value::as_f64)
        .unwrap_or(50_000.0) as i64;
    let units = json!({ "planetId": site.id, "shipType": "rocketLauncher",
                        "quantity": (metal / 2_000 * 2 / 3).max(1) });
    let target = game.site_of(neighbour(game, who)).place;
    let ships = [("large_cargo", 2)];
    // Half as much crystal and a tenth of deuterium come with it.
    let cargo = (metal * 2 / 3).min(28_000);
    let sent = flight(&site, "transport", "planet", target, &ships, cargo);
    let units = &units;
    let sent = &sent;
    join_all((0..6).map(|number| async move {
        let command = game.new_command();
        if number % 2 == 0 {
            let (path, id) = ("/api/shipyard/build", "/data/orderId");
            game.order("race: one stock", who, path, units.clone(), &command, id)
                .await
        } else {
            let path = "/api/fleet/send";
            game.order("race: one stock", who, path, sent.clone(), &command, FLEET)
                .await
        }
    }))
    .await;
}

/// Four buyers and the seller, who wants to take the offer back.
async fn one_listing(game: &Arc<Game>, who: usize) {
    let Some(listing) = offer(game, who).await else {
        return;
    };
    let path = format!("/api/marketplace/listings/{listing}");
    let cancel = async {
        if chance(50) {
            game.send("race: cancel trade", who, Method::DELETE, &path, None)
                .await;
        }
    };
    let buyers = join_all((0..4).map(|_| accept(game, neighbour(game, who), &listing)));
    tokio::join!(cancel, buyers);
}

/// The same ships, sent five times.
async fn one_group_of_ships(game: &Arc<Game>, who: usize) {
    let from = game.site_of(who).clone();
    let target = game.site_of(neighbour(game, who)).place;
    let ships = [("light_fighter", number(20, 60)), ("small_cargo", 3)];
    let body = flight(&from, "transport", "planet", target, &ships, 300);
    let body = &body;
    let same = game.new_command();
    let same = &same;
    join_all((0..5).map(|number| async move {
        let command = if number < 2 {
            same.clone()
        } else {
            game.new_command()
        };
        let path = "/api/fleet/send";
        game.order("race: one fleet", who, path, body.clone(), &command, FLEET)
            .await
    }))
    .await;
}

async fn one_recall(game: &Arc<Game>, who: usize) {
    if let Some(fleet) = own_fleets(game, who).await.first() {
        let id = fleet["fleetId"].as_str().unwrap_or_default();
        let path = format!("/api/fleet/{id}/recall");
        let path = path.as_str();
        join_all((0..4).map(|_| game.send("race: one recall", who, Method::POST, path, None)))
            .await;
    }
}

/// The leader and members at one treasury.
async fn one_treasury(game: &Arc<Game>, who: usize) {
    let Some(alliance) = game.people[who].alliance else {
        return;
    };
    let near = who.saturating_sub(20)..(who + 20).min(game.active);
    let founder = near
        .clone()
        .find(|&other| {
            game.people[other].alliance == Some(alliance) && game.people[other].is_founder
        })
        .unwrap_or(who);
    join_all((0..5).map(|number| async move {
        let (player, path) = if number < 4 {
            (founder, "/api/alliance/treasury/withdraw")
        } else {
            (who, "/api/alliance/treasury/deposit")
        };
        let body = json!({ "planetId": game.site_of(player).id, "metal": 20_000,
                           "ships": { "small_cargo": 5 } });
        let command = game.new_command();
        game.order("race: one treasury", player, path, body, &command, FLEET)
            .await
    }))
    .await;
}

async fn one_gate(game: &Arc<Game>, who: usize) {
    let moons: Vec<i32> = game.people[who]
        .sites
        .iter()
        .filter_map(|site| site.moon)
        .collect();
    let [first, second, ..] = moons[..] else {
        return;
    };
    let path = format!("/api/moons/{first}/jump-gate");
    let path = path.as_str();
    join_all((0..3).map(|_| {
        let body = json!({ "toMoonId": second, "ships": { "lightFighter": 5 } });
        game.post("race: one jump gate", who, path, body)
    }))
    .await;
}

async fn one_dock(game: &Arc<Game>, who: usize) {
    let path = format!("/api/planets/{}/space-dock/claim", game.site_of(who).id);
    let path = path.as_str();
    join_all((0..3).map(|_| game.send("race: one dock", who, Method::POST, path, None))).await;
}

/// More than the Dark Matter is enough for.
async fn one_wallet(game: &Arc<Game>, who: usize) {
    join_all((0..4).map(|_| async move {
        let body = json!({ "item": "booster-fleet-speed", "price": 800 });
        let path = "/api/shop/purchases";
        let command = game.new_command();
        let id = "/data/purchaseId";
        game.order("race: one wallet", who, path, body, &command, id)
            .await
    }))
    .await;
}

/// The notice three times, the player's own check and cancel, and then a refund
/// while the player spends what was bought.
async fn one_payment(game: &Arc<Game>, who: usize) {
    let Some((order, session)) = checkout(game, who).await else {
        return;
    };
    game.bank.finish(&session, "paid", "succeeded");
    let paid = || {
        let kind = "checkout.session.completed";
        game.bank
            .session_event(kind, &session, "whsec_current", unix_now())
    };
    let check = format!("/api/payments/orders/{order}/check");
    let cancel = format!("/api/payments/orders/{order}/cancel");
    let ask = |kind, path| game.send(kind, who, Method::POST, path, None);
    tokio::join!(
        notice(game, who, paid()),
        notice(game, who + 1, paid()),
        notice(game, who + 2, paid()),
        ask("race: check payment", check.as_str()),
        ask("race: cancel payment", cancel.as_str()),
    );
    if chance(50) {
        return;
    }
    // The provider counts sessions and payments alike.
    let Some(payment) = session.rsplit('_').next().map(|n| format!("pi_{n}")) else {
        return;
    };
    let refund = async {
        // The whole price of the smallest pack.
        let form = format!("payment_intent={payment}&amount=299");
        let answer = game
            .http
            .post(format!("{}/v1/refunds", game.bank.base_url()))
            .header("authorization", "Bearer sk_test_fake_key")
            .header("stripe-version", "2026-12-16.endive")
            .header("idempotency-key", format!("load-{payment}"))
            .header("content-type", "application/x-www-form-urlencoded")
            .body(form)
            .send()
            .await;
        let Ok(answer) = answer else {
            return;
        };
        let text = answer.text().await.unwrap_or_default();
        let made: Value = serde_json::from_str(&text).unwrap_or_default();
        if made["id"].is_null() {
            return;
        }
        game.bank
            .set_refund_status(&as_text(&made["id"]), "succeeded");
        let signed = || {
            game.bank
                .payment_event("refund.updated", &payment, "whsec_current", unix_now())
        };
        tokio::join!(notice(game, who, signed()), notice(game, who + 1, signed()));
    };
    let body = json!({ "item": "booster-production-bronze", "price": 500 });
    let command = game.new_command();
    let id = "/data/purchaseId";
    let spend = game.order(
        "race: spend refund",
        who,
        "/api/shop/purchases",
        body,
        &command,
        id,
    );
    tokio::join!(refund, spend);
}
