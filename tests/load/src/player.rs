//! What a player does. Nobody waits for anybody: each one reads pages, gives
//! orders and pauses, and some press the same button twice.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use rand::Rng;
use reqwest::Method;
use serde_json::{json, Value};

use crate::game::{Answer, Game, Place, Site};
use crate::races;

const FLEET: &str = "/data/fleet/fleetId";
const LISTING: &str = "/data/listing/id";

pub fn chance(percent: u32) -> bool {
    rand::thread_rng().gen_range(0..100) < percent
}

pub fn number(from: i64, to: i64) -> i64 {
    rand::thread_rng().gen_range(from..=to)
}

fn one_of<'a>(names: &[&'a str]) -> &'a str {
    names[rand::thread_rng().gen_range(0..names.len())]
}

/// Plays until the run is over. The pauses are of random length around `pause`.
pub async fn play(game: Arc<Game>, who: usize, pause: Duration) {
    // Not all at once.
    tokio::time::sleep(pause.mul_f64(rand::random::<f64>() * 5.0)).await;
    while !game.is_over() {
        act(&game, who).await;
        // The time between independent decisions is distributed like this.
        let wait = -(1.0 - rand::random::<f64>()).ln();
        tokio::time::sleep(pause.mul_f64(wait.min(8.0))).await;
    }
}

async fn act(game: &Arc<Game>, who: usize) {
    match number(0, 999) {
        0..=429 => read(game, who).await,
        430..=509 => build(game, who).await,
        510..=534 => research(game, who).await,
        535..=614 => units(game, who).await,
        615..=694 => fly(game, who, "transport").await,
        695..=724 => fly(game, who, "deploy").await,
        725..=754 => fly(game, who, "espionage").await,
        755..=784 => fly(game, who, "attack").await,
        785..=799 => fly(game, who, "expedition").await,
        800..=806 => fly(game, who, "harvest").await,
        807..=809 => fly(game, who, "colonize").await,
        810..=824 => recall(game, who).await,
        825..=829 => missiles(game, who).await,
        830..=859 => trade(game, who).await,
        860..=874 => treasury(game, who).await,
        875..=894 => chat(game, who).await,
        895..=909 => message(game, who).await,
        910..=919 => buy(game, who).await,
        920..=926 => pay(game, who).await,
        927..=939 => moon(game, who).await,
        940..=944 => cancel_an_order(game, who).await,
        945..=949 => dock(game, who).await,
        950..=954 => join_forces(game, who).await,
        955..=960 => defend(game, who).await,
        961..=963 => destroy_a_moon(game, who).await,
        _ => races::race(game, who).await,
    }
}

async fn read(game: &Game, who: usize) {
    let site = game.site_of(who).clone();
    let (galaxy, system, _) = site.place;
    let (kind, path) = match number(0, 19) {
        0..=3 => ("read planets", "/api/planets".into()),
        4..=5 => ("read planet", format!("/api/planets/{}", site.id)),
        6..=7 => ("read fleets", "/api/fleet".into()),
        8 => ("read incoming fleets", "/api/fleet/incoming".into()),
        9 => ("read past fleets", "/api/fleet/past".into()),
        10..=11 => ("read galaxy", format!("/api/galaxy/{galaxy}/{system}")),
        12 => ("read messages", "/api/messages".into()),
        13 => ("read notifications", "/api/notifications".into()),
        14 => ("read research", "/api/research".into()),
        15 => ("read leaderboard", "/api/leaderboard".into()),
        16 => ("read market", "/api/marketplace/listings".into()),
        17 => ("read unread count", "/api/messages/unread-count".into()),
        18 => ("read alliance", "/api/alliance".into()),
        _ => ("read universes", "/api/universe".into()),
    };
    game.read(kind, who, &path).await;
}

/// Sends an order as people do: mostly once, sometimes twice at once. A page
/// gives both clicks the same key; a program that uses the interface may not.
async fn click(
    game: &Arc<Game>,
    kind: &'static str,
    who: usize,
    path: &str,
    body: Value,
    id: &'static str,
) -> Answer {
    let command = game.new_command();
    if chance(92) {
        return game.order(kind, who, path, body, &command, id).await;
    }
    let second = if chance(70) {
        command.clone()
    } else {
        game.new_command()
    };
    tokio::join!(
        game.order(kind, who, path, body.clone(), &command, id),
        game.order(kind, who, path, body, &second, id)
    )
    .0
}

async fn build(game: &Arc<Game>, who: usize) {
    let site = game.site_of(who).id;
    let building = one_of(&[
        "metalMine",
        "crystalMine",
        "deuteriumSynthesizer",
        "solarPlant",
        "metalStorage",
        "roboticsFactory",
        "shipyard",
        "researchLab",
    ]);
    let path = format!("/api/planets/{site}/build");
    let body = json!({ "buildingType": building });
    click(game, "build", who, &path, body, "/data/queueId").await;
}

async fn research(game: &Arc<Game>, who: usize) {
    let technology = one_of(&[
        "energyTechnology",
        "computerTechnology",
        "espionageTechnology",
        "weaponsTechnology",
        "combustionDrive",
        "astrophysics",
    ]);
    let body = json!({ "technologyType": technology });
    click(
        game,
        "research",
        who,
        "/api/research/start",
        body,
        "/data/queueId",
    )
    .await;
}

async fn units(game: &Arc<Game>, who: usize) {
    let body = json!({
        "planetId": game.site_of(who).id,
        "shipType": one_of(&["smallCargo", "largeCargo", "lightFighter", "espionageProbe",
                             "rocketLauncher", "lightLaser", "recycler", "solarSatellite"]),
        "quantity": number(1, 8),
    });
    click(
        game,
        "build units",
        who,
        "/api/shipyard/build",
        body,
        "/data/orderId",
    )
    .await;
}

pub fn flight(
    from: &Site,
    mission: &str,
    kind: &str,
    target: Place,
    ships: &[(&str, i64)],
    cargo: i64,
) -> Value {
    json!({
        "mission": mission,
        "sourceKind": "planet",
        "originPlanetId": from.id.to_string(),
        "targetKind": kind,
        "targetGalaxy": target.0,
        "targetSystem": target.1,
        "targetPosition": target.2,
        "ships": ships.iter()
            .map(|(ship, count)| json!({ "shipType": ship, "count": count }))
            .collect::<Vec<_>>(),
        "cargo": { "metal": cargo, "crystal": cargo / 2, "deuterium": cargo / 10 },
        "speedPercent": 100,
        "holdSeconds": i64::from(matches!(mission, "expedition" | "acs_defend")) * 60,
    })
}

/// Somebody of another alliance. An alliance is twenty accounts in a row.
pub fn rival(game: &Game, who: usize) -> usize {
    let far = who as i64 + number(20, 60) * if chance(50) { 1 } else { -1 };
    far.rem_euclid(game.active as i64) as usize
}

/// A fleet that stands by an ally, whose depot then gives it fuel to stay.
async fn defend(game: &Arc<Game>, who: usize) {
    let alliance = game.people[who].alliance;
    let host = neighbour(game, who);
    if alliance.is_none() || game.people[host].alliance != alliance || host == who {
        return;
    }
    let place = game.site_of(host).clone();
    let from = game.site_of(who).clone();
    let ships = [("light_fighter", 5)];
    let body = flight(&from, "acs_defend", "planet", place.place, &ships, 0);
    let answer = click(game, "fly defend", who, "/api/fleet/send", body, FLEET).await;
    let Some(fleet) = answer.body.pointer(FLEET).map(as_text) else {
        return;
    };
    // By then it has landed, even if the worker is late.
    tokio::time::sleep(Duration::from_secs(30)).await;
    if !game.is_over() {
        let command = game.new_command();
        let body = json!({ "fleetId": fleet, "holdSeconds": 60, "commandId": command });
        let path = format!("/api/depot/{}/supply", place.id);
        tokio::join!(
            game.post("supply from depot", host, &path, body.clone()),
            game.post("supply from depot", host, &path, body)
        );
    }
}

async fn destroy_a_moon(game: &Arc<Game>, who: usize) {
    let from = game.people[who].sites[0].clone();
    let target = (0..20)
        .map(|_| game.site_of(rival(game, who)))
        .find(|site| site.moon.is_some());
    if let Some(target) = target {
        let ships = [("deathstar", 1)];
        let body = flight(&from, "destroy", "moon", target.place, &ships, 0);
        click(game, "fly destroy", who, "/api/fleet/send", body, FLEET).await;
    }
}

/// Where wreckage lies. The list is long, and any of its places will do.
async fn some_debris(game: &Arc<Game>, who: usize) -> Option<Place> {
    let answer = game.read("read debris", who, "/api/debris?limit=50").await;
    let data = &answer.body["data"];
    let fields = data
        .as_array()
        .or_else(|| data.as_object()?.values().find_map(Value::as_array))?;
    if fields.is_empty() {
        return None;
    }
    let field = &fields[number(0, fields.len() as i64 - 1) as usize];
    let part = |name: &str| {
        let value = field.get(name).or_else(|| field["coordinates"].get(name));
        value?.as_i64().map(|value| value as i32)
    };
    Some((part("galaxy")?, part("system")?, part("position")?))
}

/// Somebody who lives nearby. Most fleets in this game do not fly far.
pub fn neighbour(game: &Game, who: usize) -> usize {
    let near = who as i64 + number(1, 30) * if chance(50) { 1 } else { -1 };
    near.rem_euclid(game.active as i64) as usize
}

async fn fly(game: &Arc<Game>, who: usize, mission: &'static str) {
    let from = game.site_of(who).clone();
    let (galaxy, system, position) = from.place;
    let near = match mission {
        "attack" | "espionage" => game.site_of(rival(game, who)).place,
        "harvest" => match some_debris(game, who).await {
            Some(place) => place,
            None => return,
        },
        _ => game.site_of(neighbour(game, who)).place,
    };
    let (label, kind, target, ships, cargo): (_, _, Place, Vec<(&str, i64)>, i64) = match mission {
        "transport" => (
            "fly transport",
            "planet",
            if chance(50) {
                game.site_of(who).place
            } else {
                near
            },
            vec![("small_cargo", number(1, 5))],
            number(100, 5_000),
        ),
        "deploy" => (
            "fly deploy",
            "planet",
            game.site_of(who).place,
            vec![("small_cargo", 1), ("light_fighter", number(1, 5))],
            number(0, 1_000),
        ),
        "espionage" => (
            "fly espionage",
            "planet",
            near,
            vec![("espionage_probe", number(1, 5))],
            0,
        ),
        "attack" => (
            "fly attack",
            "planet",
            near,
            vec![
                ("light_fighter", number(5, 30)),
                ("cruiser", number(1, 5)),
                ("small_cargo", number(1, 5)),
            ],
            0,
        ),
        "expedition" => (
            "fly expedition",
            "expedition_slot",
            (galaxy, system, 16),
            vec![("small_cargo", 5), ("light_fighter", 5)],
            0,
        ),
        "harvest" => ("fly harvest", "debris", near, vec![("recycler", 2)], 0),
        _ => (
            "fly colonize",
            "empty_coordinate",
            (
                galaxy,
                system,
                if position == 1 {
                    2
                } else {
                    number(1, 3) as i32
                },
            ),
            vec![("colony_ship", 1)],
            500,
        ),
    };
    let body = flight(&from, mission, kind, target, &ships, cargo);
    click(game, label, who, "/api/fleet/send", body, FLEET).await;
}

/// The ids of fleets that this player has under way.
pub async fn own_fleets(game: &Game, who: usize) -> Vec<Value> {
    let answer = game.read("read fleets", who, "/api/fleet").await;
    let list = &answer.body["data"];
    list.as_array()
        .or_else(|| list["fleets"].as_array())
        .cloned()
        .unwrap_or_default()
}

async fn recall(game: &Arc<Game>, who: usize) {
    if let Some(fleet) = own_fleets(game, who).await.first() {
        let id = fleet["fleetId"].as_str().unwrap_or_default();
        let path = format!("/api/fleet/{id}/recall");
        game.send("recall fleet", who, Method::POST, &path, None)
            .await;
    }
}

async fn missiles(game: &Arc<Game>, who: usize) {
    let from = game.site_of(who).id;
    let (galaxy, system, position) = game.site_of(rival(game, who)).place;
    let body = json!({
        "originPlanetId": from.to_string(), "targetGalaxy": galaxy, "targetSystem": system,
        "targetPosition": position, "missiles": 1,
    });
    click(
        game,
        "fire missile",
        who,
        "/api/missiles/launch",
        body,
        "/data/attack/attackId",
    )
    .await;
}

pub async fn offer(game: &Arc<Game>, who: usize) -> Option<String> {
    let given = one_of(&["metal", "crystal", "deuterium"]);
    let wanted = if given == "metal" { "crystal" } else { "metal" };
    let amount = number(10, 80) * 100;
    // Within the band around the reference ratio of 3 : 2 : 1.
    let worth = |resource: &str| match resource {
        "metal" => 1.0,
        "crystal" => 1.5,
        _ => 3.0,
    };
    let price = (amount as f64 * worth(given) / worth(wanted)) as i64;
    let body = json!({
        "planetId": game.site_of(who).id,
        "offered": { "resource": given, "amount": amount },
        "wanted": { "resource": wanted, "amount": price },
        "ships": { "small_cargo": 4 },
    });
    let path = "/api/marketplace/listings";
    let answer = click(game, "offer trade", who, path, body, LISTING).await;
    answer.body.pointer(LISTING).map(as_text)
}

pub fn as_text(id: &Value) -> String {
    id.as_str().map_or_else(|| id.to_string(), str::to_string)
}

pub async fn accept(game: &Arc<Game>, who: usize, listing: &str) {
    let path = format!("/api/marketplace/listings/{listing}/accept");
    let body = json!({ "planetId": game.site_of(who).id, "ships": { "small_cargo": 5 } });
    click(game, "accept trade", who, &path, body, LISTING).await;
}

async fn trade(game: &Arc<Game>, who: usize) {
    if chance(45) {
        offer(game, who).await;
        return;
    }
    let path = "/api/marketplace/listings";
    let answer = game.read("read market", who, path).await;
    let listings = answer.body["data"]["listings"].as_array().cloned();
    let listings = listings.unwrap_or_default();
    if !listings.is_empty() {
        // The first of the list is what everybody sees and wants.
        let listing = &listings[number(0, listings.len().min(5) as i64 - 1) as usize];
        accept(game, who, &as_text(&listing["id"])).await;
    }
}

async fn treasury(game: &Arc<Game>, who: usize) {
    if game.people[who].alliance.is_none() {
        return;
    }
    let is_deposit = !game.people[who].is_founder || chance(40);
    let body = json!({
        "planetId": game.site_of(who).id, "metal": number(1, 5_000), "crystal": number(1, 2_000),
        "ships": { "small_cargo": 3 },
    });
    let (kind, path) = if is_deposit {
        ("treasury deposit", "/api/alliance/treasury/deposit")
    } else {
        ("treasury withdraw", "/api/alliance/treasury/withdraw")
    };
    click(game, kind, who, path, body, FLEET).await;
}

async fn chat(game: &Arc<Game>, who: usize) {
    let answer = game
        .read("read chat channels", who, "/api/chat/channels")
        .await;
    let channels = &answer.body["data"];
    let channels = channels
        .as_array()
        .or_else(|| channels["channels"].as_array());
    let Some(channel) = channels.and_then(|all| all.get(number(0, all.len() as i64 - 1) as usize))
    else {
        return;
    };
    let path = format!("/api/chat/channels/{}/lines", as_text(&channel["id"]));
    game.read("read chat", who, &path).await;
    let text = format!("Who trades metal for crystal? {}", number(1, 1_000_000));
    let body = json!({ "text": text });
    click(game, "chat", who, &path, body, "/data/line/id").await;
}

async fn message(game: &Arc<Game>, who: usize) {
    let other = neighbour(game, who);
    if other == who {
        return;
    }
    let body = json!({
        "to": game.people[other].name, "subject": "Trade",
        "body": format!("I have {} crystal for you.", number(1, 100_000)),
    });
    let path = "/api/messages/send";
    click(game, "message", who, path, body, "/data/messageId").await;
}

pub async fn buy(game: &Arc<Game>, who: usize) {
    let (item, price) = [
        ("booster-production-bronze", 500),
        ("booster-fleet-speed", 800),
        ("booster-building", 1000),
    ][number(0, 2) as usize];
    let mut body = json!({ "item": item, "price": price });
    if chance(10) {
        body["giftTo"] = game.people[neighbour(game, who)].name.clone().into();
    }
    let path = "/api/shop/purchases";
    click(game, "buy in shop", who, path, body, "/data/purchaseId").await;
}

/// The order number and the session at the provider.
pub async fn checkout(game: &Arc<Game>, who: usize) -> Option<(String, String)> {
    let body = json!({
        "pack": "dm-500", "currency": "USD", "provider": "stripe", "country": "PT",
        "acceptTerms": true, "acceptImmediateDelivery": true, "confirmAge": true,
        "locale": "pt-PT",
    });
    let command = game.new_command();
    let answer = game
        .order(
            "checkout",
            who,
            "/api/payments/orders",
            body,
            &command,
            "/data/order/id",
        )
        .await;
    let order = as_text(answer.body.pointer("/data/order/id")?);
    let link = answer.body.pointer("/data/redirectUrl")?.as_str()?;
    Some((order, link.rsplit('/').next()?.to_string()))
}

/// As the provider does: with its signature, and without a session here.
pub async fn notice(
    game: &Game,
    who: usize,
    notice: adapter_provider_payments::fake::SignedWebhook,
) {
    for _ in 0..20 {
        let url = format!(
            "{}/api/webhooks/payments/stripe",
            game.gateways[who % game.gateways.len()]
        );
        let started = std::time::Instant::now();
        let mut request = game.http.post(url).body(notice.body.clone());
        for (name, value) in &notice.headers {
            request = request.header(name, value);
        }
        let status = match request.send().await {
            Ok(answer) => answer.status().as_u16(),
            Err(_) => 0,
        };
        let took = started.elapsed();
        game.measured
            .note("payment notice", status, took, &Value::Null);
        if (200..300).contains(&status) || game.is_over() {
            return;
        }
        // A provider tries again for days.
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("a clock after 1970")
        .as_secs() as i64
}

async fn pay(game: &Arc<Game>, who: usize) {
    let Some((order, session)) = checkout(game, who).await else {
        return;
    };
    let path = format!("/api/payments/orders/{order}");
    if chance(15) {
        let path = format!("{path}/cancel");
        game.send("cancel payment", who, Method::POST, &path, None)
            .await;
        return;
    }
    game.bank.finish(&session, "paid", "succeeded");
    let kind = "checkout.session.completed";
    let signed = game
        .bank
        .session_event(kind, &session, "whsec_current", unix_now());
    notice(game, who, signed).await;
}

async fn moon(game: &Arc<Game>, who: usize) {
    let Some(moon) = game.people[who].sites.iter().find_map(|site| site.moon) else {
        read(game, who).await;
        return;
    };
    if chance(50) {
        let (galaxy, system, position) = game.site_of(neighbour(game, who)).place;
        let body = json!({ "targetGalaxy": galaxy, "targetSystem": system,
                           "targetPosition": position });
        let path = format!("/api/moons/{moon}/phalanx");
        game.post("phalanx", who, &path, body).await;
    } else {
        let body = json!({ "shipType": "lightFighter", "quantity": number(1, 3) });
        let path = format!("/api/moons/{moon}/units");
        click(game, "build moon units", who, &path, body, "/data/orderId").await;
    }
}

async fn cancel_an_order(game: &Arc<Game>, who: usize) {
    let site = game.site_of(who).id;
    let path = format!("/api/shipyard/{site}/queue");
    let answer = game.read("read unit queue", who, &path).await;
    let queue = &answer.body["data"];
    let queue = queue.as_array().or_else(|| queue["queue"].as_array());
    let Some(order) = queue.and_then(|queue| queue.last()) else {
        return;
    };
    let path = format!("{path}/{}/cancel", as_text(&order["orderId"]));
    game.send("cancel unit order", who, Method::POST, &path, None)
        .await;
}

async fn dock(game: &Arc<Game>, who: usize) {
    let path = format!("/api/planets/{}/space-dock/claim", game.site_of(who).id);
    game.send("claim dock", who, Method::POST, &path, None)
        .await;
}

/// An attack that a second player joins.
async fn join_forces(game: &Arc<Game>, who: usize) {
    let friend = who ^ 1;
    if friend >= game.active {
        return;
    }
    let from = game.site_of(who).clone();
    let target = game.site_of(rival(game, who)).place;
    let body = flight(
        &from,
        "attack",
        "planet",
        target,
        &[("light_fighter", 10)],
        0,
    );
    let answer = click(game, "fly attack", who, "/api/fleet/send", body, FLEET).await;
    let Some(fleet) = answer.body.pointer(FLEET) else {
        return;
    };
    let body = json!({ "fleetId": as_text(fleet) });
    let answer = game.post("open group", who, "/api/acs", body).await;
    let group = [
        "/data/group/groupId",
        "/data/groupId",
        "/data/group/id",
        "/data/id",
    ]
    .iter()
    .find_map(|path| answer.body.pointer(path))
    .map(as_text);
    let Some(group) = group else {
        return;
    };
    let body = json!({ "username": game.people[friend].name });
    let path = format!("/api/acs/{group}/invitations");
    game.post("invite to group", who, &path, body).await;
    let body = json!({
        "sourceKind": "planet", "originPlanetId": game.site_of(friend).id.to_string(),
        "ships": [{ "shipType": "light_fighter", "count": 5 }],
    });
    let path = format!("/api/acs/{group}/join");
    click(game, "join group", friend, &path, body, FLEET).await;
}

/// Keeps a window open. Reading stops when the run is over.
pub async fn watch(game: Arc<Game>, who: usize) {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    while !game.is_over() {
        let Some(token) = game.token(who).await else {
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        };
        let mut request = game
            .socket
            .as_str()
            .into_client_request()
            .expect("an address");
        request.headers_mut().insert(
            "authorization",
            format!("Bearer {token}").parse().expect("a token"),
        );
        let started = std::time::Instant::now();
        let opened = tokio_tungstenite::connect_async(request).await;
        let status = if opened.is_ok() { 200 } else { 0 };
        game.measured
            .note("open socket", status, started.elapsed(), &Value::Null);
        if let Ok((mut socket, _)) = opened {
            loop {
                match tokio::time::timeout(Duration::from_secs(1), socket.next()).await {
                    Ok(Some(Ok(_))) => {
                        game.events_received.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(_) => break,
                    Err(_) if game.is_over() => return,
                    Err(_) => {}
                }
            }
            if !game.is_over() {
                game.sockets_lost.fetch_add(1, Ordering::Relaxed);
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
