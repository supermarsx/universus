//! The open connections of this process and what each of them is sent.
//!
//! Nobody waits for a connection: each has a queue of fixed length, and one
//! whose queue is full is closed. Its window connects again and loads anew.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use platform_auth::AuthUser;
use platform_db::{LiveAudience, LiveContent, LiveEvent};
use serde::Serialize;
use tokio::sync::{mpsc, watch};

use crate::bridge::BusEvent;
use crate::channels::{channel_of, player_channel, ChannelError};

/// Windows and devices of one account at the same time.
pub(crate) const MAX_CONNECTIONS_PER_PLAYER: usize = 20;

/// The event with which triggers ask for a look at a player's sessions.
const SESSION_CHECK: &str = "session.check";

/// A frame as it goes over the wire, built once for all who get it.
pub(crate) type Frame = Arc<str>;

#[derive(Clone, Default)]
pub(crate) struct ConnectionHub {
    inner: Arc<Mutex<HubState>>,
    pub(crate) dropped_events: Arc<AtomicU64>,
    pub(crate) backpressure_disconnects: Arc<AtomicU64>,
}

/// Ids of accounts repeat in other shards, so the universe is part of the key.
type Player = (Option<i64>, String);

#[derive(Default)]
struct HubState {
    next_connection_id: u64,
    connections: HashMap<u64, ConnectionEntry>,
    by_player: HashMap<Player, HashSet<u64>>,
}

struct ConnectionEntry {
    player: Player,
    /// Whose journal it is told from. Empty without a database.
    shard_id: String,
    /// For events of the publishing route.
    subscriptions: HashSet<String>,
    /// Channels of the journal that the window does not want. What it may have
    /// is decided with each event, not here.
    silenced: HashSet<String>,
    outbound: mpsc::Sender<Frame>,
    control: watch::Sender<Control>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Control {
    /// Counts the requests to look at the session again.
    pub(crate) checks: u64,
    /// Counts those to all of a universe, which each connection follows at a
    /// moment of its own, so that they do not all ask at once.
    pub(crate) spread_checks: u64,
    pub(crate) close: Option<CloseCause>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseCause {
    TooSlow,
    /// The journal cannot be read, so silence would not mean that nothing
    /// happened.
    EventsUnavailable,
}

pub(crate) struct ConnectionHandle {
    pub(crate) id: u64,
    pub(crate) outbound: mpsc::Receiver<Frame>,
    pub(crate) control: watch::Receiver<Control>,
    pub(crate) initial_subscriptions: Vec<String>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum EventFrame<'a> {
    Event {
        event_id: &'a str,
        channel: &'a str,
        event: &'a str,
        sequence: u64,
    },
}

fn event_frame(event_id: &str, channel: &str, event: &str, sequence: u64) -> Frame {
    serde_json::to_string(&EventFrame::Event {
        event_id,
        channel,
        event,
        sequence,
    })
    .expect("strings and numbers are valid JSON")
    .into()
}

impl ConnectionHub {
    fn state(&self) -> MutexGuard<'_, HubState> {
        self.inner.lock().expect("realtime hub lock poisoned")
    }

    /// `None` if the player has too many connections.
    pub(crate) fn register(
        &self,
        user: &AuthUser,
        shard_id: &str,
        queue_capacity: usize,
    ) -> Option<ConnectionHandle> {
        let (outbound_tx, outbound) = mpsc::channel(queue_capacity);
        let (control_tx, control) = watch::channel(Control::default());
        let mut subscriptions = HashSet::from(["global".to_string()]);
        if let Some(universe_id) = user.universe_id {
            subscriptions.insert(format!("u:{universe_id}"));
            subscriptions.insert(player_channel(universe_id, &user.user_id));
            subscriptions.insert(platform_events::user_notification_channel(
                universe_id,
                &user.user_id,
            ));
        }
        let mut initial_subscriptions = subscriptions.iter().cloned().collect::<Vec<_>>();
        initial_subscriptions.sort();

        let player = (user.universe_id, user.user_id.clone());
        let mut state = self.state();
        state.next_connection_id += 1;
        let id = state.next_connection_id;
        let own = state.by_player.entry(player.clone()).or_default();
        if own.len() >= MAX_CONNECTIONS_PER_PLAYER {
            return None;
        }
        own.insert(id);
        state.connections.insert(
            id,
            ConnectionEntry {
                player,
                shard_id: shard_id.to_string(),
                subscriptions,
                silenced: HashSet::new(),
                outbound: outbound_tx,
                control: control_tx,
            },
        );
        Some(ConnectionHandle {
            id,
            outbound,
            control,
            initial_subscriptions,
        })
    }

    pub(crate) fn remove(&self, connection_id: u64) {
        self.state().remove(connection_id);
    }

    /// The caller has checked that this connection may listen there.
    pub(crate) fn subscribe(
        &self,
        connection_id: u64,
        channel: &str,
        max_subscriptions: usize,
    ) -> Result<(), ChannelError> {
        let mut state = self.state();
        let entry = state
            .connections
            .get_mut(&connection_id)
            .ok_or(ChannelError::Disconnected)?;
        if entry.subscriptions.len() >= max_subscriptions && !entry.subscriptions.contains(channel)
        {
            return Err(ChannelError::TooManySubscriptions);
        }
        entry.silenced.remove(channel);
        entry.subscriptions.insert(channel.to_string());
        Ok(())
    }

    pub(crate) fn unsubscribe(
        &self,
        connection_id: u64,
        channel: &str,
        max_subscriptions: usize,
    ) -> Result<(), ChannelError> {
        let mut state = self.state();
        let entry = state
            .connections
            .get_mut(&connection_id)
            .ok_or(ChannelError::Disconnected)?;
        if entry.silenced.len() >= max_subscriptions && !entry.silenced.contains(channel) {
            return Err(ChannelError::TooManySubscriptions);
        }
        entry.subscriptions.remove(channel);
        entry.silenced.insert(channel.to_string());
        Ok(())
    }

    /// An event of the publishing route, for those who subscribed.
    pub(crate) fn dispatch(&self, event: &BusEvent) -> usize {
        let frame = event_frame(
            &event.event_id,
            &event.channel,
            &event.event,
            event.sequence,
        );
        let mut state = self.state();
        let listeners = state
            .connections
            .iter()
            .filter(|(_, entry)| entry.subscriptions.contains(&event.channel))
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        self.send(&mut state, listeners, &frame)
    }

    /// Events of the journal, in the order they were read.
    pub(crate) fn deliver(&self, events: Vec<LiveEvent>, queue_capacity: usize) {
        let mut state = self.state();
        for event in condense(events, (queue_capacity / 2).max(1)) {
            let candidates = match &event.audience {
                LiveAudience::Player {
                    universe_id,
                    user_id,
                } => state.of_player(*universe_id, *user_id),
                LiveAudience::Universe { universe_id } => {
                    let everybody = state.of_universe(*universe_id).collect::<Vec<_>>();
                    for id in &everybody {
                        state.connections[id]
                            .control
                            .send_modify(|control| control.spread_checks += 1);
                    }
                    everybody
                }
                LiveAudience::ChatChannel {
                    universe_id,
                    members: Some(members),
                    hidden_from,
                    ..
                } => members
                    .iter()
                    .filter(|member| !hidden_from.contains(member))
                    .flat_map(|member| state.of_player(*universe_id, *member))
                    .collect(),
                LiveAudience::ChatChannel {
                    universe_id,
                    members: None,
                    hidden_from,
                    ..
                } => {
                    let hidden = hidden_from
                        .iter()
                        .flat_map(|reader| state.of_player(*universe_id, *reader))
                        .collect::<HashSet<_>>();
                    state
                        .of_universe(*universe_id)
                        .filter(|id| !hidden.contains(id))
                        .collect()
                }
            };
            if event.event_type == SESSION_CHECK {
                let before = universe_then(&event)
                    .map(|(universe_id, user_id)| state.of_player(universe_id, user_id));
                for id in candidates.into_iter().chain(before.unwrap_or_default()) {
                    if let Some(entry) = state.connections.get(&id) {
                        entry.control.send_modify(|control| control.checks += 1);
                    }
                }
                continue;
            }
            let channel = channel_of(&event);
            let listeners = candidates
                .into_iter()
                .filter(|id| {
                    state
                        .connections
                        .get(id)
                        .is_some_and(|entry| !entry.silenced.contains(&channel))
                })
                .collect::<Vec<_>>();
            if !listeners.is_empty() {
                self.send(&mut state, listeners, &journal_frame(&event, &channel));
            }
        }
    }

    pub(crate) fn close_shard(&self, shard_id: &str, cause: CloseCause) {
        let mut state = self.state();
        let ended = state
            .connections
            .iter()
            .filter(|(_, entry)| entry.shard_id == shard_id)
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        for id in ended {
            state.connections[&id]
                .control
                .send_modify(|control| control.close = Some(cause));
            state.remove(id);
        }
    }

    fn send(&self, state: &mut HubState, listeners: Vec<u64>, frame: &Frame) -> usize {
        let mut delivered = 0;
        for id in listeners {
            let Some(entry) = state.connections.get(&id) else {
                continue;
            };
            match entry.outbound.try_send(frame.clone()) {
                Ok(()) => delivered += 1,
                Err(mpsc::error::TrySendError::Full(_)) => {
                    self.dropped_events.fetch_add(1, Ordering::Relaxed);
                    self.backpressure_disconnects
                        .fetch_add(1, Ordering::Relaxed);
                    entry
                        .control
                        .send_modify(|control| control.close = Some(CloseCause::TooSlow));
                    state.remove(id);
                }
                Err(mpsc::error::TrySendError::Closed(_)) => state.remove(id),
            }
        }
        delivered
    }

    pub(crate) fn subscriber_count(&self, channel: &str) -> usize {
        self.state()
            .connections
            .values()
            .filter(|entry| entry.subscriptions.contains(channel))
            .count()
    }

    pub(crate) fn active_connections(&self) -> usize {
        self.state().connections.len()
    }

    pub(crate) fn channel_snapshot(&self) -> Vec<(String, usize)> {
        let state = self.state();
        let mut channels = HashMap::<String, usize>::new();
        for entry in state.connections.values() {
            for channel in &entry.subscriptions {
                *channels.entry(channel.clone()).or_default() += 1;
            }
        }
        let mut channels = channels.into_iter().collect::<Vec<_>>();
        channels.sort_by(|left, right| left.0.cmp(&right.0));
        channels
    }
}

impl HubState {
    fn of_player(&self, universe_id: i64, user_id: i32) -> Vec<u64> {
        self.by_player
            .get(&(Some(universe_id), user_id.to_string()))
            .map(|own| own.iter().copied().collect())
            .unwrap_or_default()
    }

    fn of_universe(&self, universe_id: i64) -> impl Iterator<Item = u64> + '_ {
        self.connections
            .iter()
            .filter(move |(_, entry)| entry.player.0 == Some(universe_id))
            .map(|(id, _)| *id)
    }

    fn remove(&mut self, id: u64) {
        let Some(entry) = self.connections.remove(&id) else {
            return;
        };
        if let Some(own) = self.by_player.get_mut(&entry.player) {
            own.remove(&id);
            if own.is_empty() {
                self.by_player.remove(&entry.player);
            }
        }
    }
}

/// Where an account was when its row changed; a merge moves it afterwards.
fn universe_then(event: &LiveEvent) -> Option<(i64, i32)> {
    match (&event.audience, &event.content) {
        (LiveAudience::Player { user_id, .. }, LiveContent::Hint(payload)) => {
            Some((payload["universeId"].as_i64()?, *user_id))
        }
        _ => None,
    }
}

fn journal_frame(event: &LiveEvent, channel: &str) -> Frame {
    let payload = match &event.content {
        LiveContent::Hint(payload) => payload.clone(),
        LiveContent::ChatLine(line) if event.event_type == "chat.edited" => serde_json::json!({
            "channelId": line.channel_id, "lineId": line.id, "text": line.text, "editedAt": line.edited_at
        }),
        LiveContent::ChatLine(line) => {
            serde_json::to_value(line).expect("a chat line is valid JSON")
        }
    };
    let envelope = platform_events::EventEnvelope {
        event_type: event.event_type.clone(),
        payload,
        emitted_at_unix: event.created_at_unix,
    };
    let text = serde_json::to_string(&envelope).expect("an envelope is valid JSON");
    // The same on every instance, so that a window recognises a repetition.
    let universe_id = match event.audience {
        LiveAudience::Player { universe_id, .. }
        | LiveAudience::Universe { universe_id }
        | LiveAudience::ChatChannel { universe_id, .. } => universe_id,
    };
    event_frame(
        &format!("u:{universe_id}:{}", event.id),
        channel,
        &text,
        u64::try_from(event.id).unwrap_or_default(),
    )
}

/// Leaves out repetitions, and replaces what would fill the queue of a healthy
/// connection by one hint to load everything: a merge or a battle with many
/// fleets must not look like a slow client.
fn condense(events: Vec<LiveEvent>, most: usize) -> Vec<LiveEvent> {
    let mut seen = HashSet::new();
    let mut fresh = Vec::new();
    // From the back: the last of equal events is the one to keep.
    for event in events.into_iter().rev() {
        let line = matches!(event.content, LiveContent::ChatLine(_));
        let key = match &event.content {
            LiveContent::Hint(payload) => payload.to_string(),
            LiveContent::ChatLine(_) => event.id.to_string(),
        };
        if line || seen.insert((audience_key(&event), event.event_type.clone(), key)) {
            fresh.push(event);
        }
    }
    fresh.reverse();

    let mut counts = HashMap::<_, usize>::new();
    for event in &fresh {
        *counts.entry(audience_key(event)).or_default() += 1;
    }
    let mut replaced = HashSet::new();
    let mut result = Vec::new();
    for mut event in fresh.into_iter().rev() {
        let key = audience_key(&event);
        if counts[&key] <= most || event.event_type == SESSION_CHECK {
            result.push(event);
        } else if replaced.insert(key) {
            let (event_type, payload) = match &mut event.audience {
                LiveAudience::Player { .. } | LiveAudience::Universe { .. } => {
                    ("state.changed", serde_json::json!({}))
                }
                LiveAudience::ChatChannel {
                    channel_id,
                    hidden_from,
                    ..
                } => {
                    hidden_from.clear();
                    (
                        "chat.changed",
                        serde_json::json!({ "channelId": channel_id }),
                    )
                }
            };
            event.event_type = event_type.to_string();
            event.content = LiveContent::Hint(payload);
            result.push(event);
        }
    }
    result.reverse();
    result
}

fn audience_key(event: &LiveEvent) -> (i64, u8, i32) {
    match event.audience {
        LiveAudience::Player {
            universe_id,
            user_id,
        } => (universe_id, 0, user_id),
        LiveAudience::Universe { universe_id } => (universe_id, 2, 0),
        LiveAudience::ChatChannel {
            universe_id,
            channel_id,
            ..
        } => (universe_id, 1, channel_id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::test_support::player;

    fn hint(id: i64, universe_id: i64, user_id: i32, event_type: &str) -> LiveEvent {
        LiveEvent {
            id,
            event_type: event_type.to_string(),
            audience: LiveAudience::Player {
                universe_id,
                user_id,
            },
            content: LiveContent::Hint(serde_json::json!({ "id": id })),
            created_at_unix: 1,
        }
    }

    fn chat(id: i64, members: Option<Vec<i32>>, hidden_from: Vec<i32>) -> LiveEvent {
        LiveEvent {
            id,
            event_type: "chat.deleted".to_string(),
            audience: LiveAudience::ChatChannel {
                universe_id: 7,
                channel_id: 3,
                members,
                hidden_from,
            },
            content: LiveContent::Hint(serde_json::json!({ "lineId": id })),
            created_at_unix: 1,
        }
    }

    fn received(handle: &mut ConnectionHandle) -> Vec<String> {
        std::iter::from_fn(|| handle.outbound.try_recv().ok())
            .map(|frame| {
                let frame = serde_json::from_str::<serde_json::Value>(&frame).unwrap();
                let event = frame["event"].as_str().unwrap();
                serde_json::from_str::<serde_json::Value>(event).unwrap()["eventType"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect()
    }

    fn bus(channel: &str, event: &str) -> BusEvent {
        BusEvent {
            event_id: event.into(),
            channel: channel.into(),
            event: event.into(),
            sequence: 1,
        }
    }

    #[test]
    fn bounded_queue_disconnects_slow_consumers() {
        let hub = ConnectionHub::default();
        let handle = hub.register(&player("1"), "", 1).unwrap();
        let mut healthy = hub.register(&player("2"), "", 8).unwrap();
        assert_eq!(hub.active_connections(), 2);
        assert_eq!(hub.dispatch(&bus("global", "one")), 2);
        assert_eq!(hub.dispatch(&bus("global", "two")), 1);
        assert_eq!(hub.active_connections(), 1);
        assert_eq!(hub.dropped_events.load(Ordering::Relaxed), 1);
        assert_eq!(handle.control.borrow().close, Some(CloseCause::TooSlow));
        assert!(healthy.outbound.try_recv().is_ok() && healthy.outbound.try_recv().is_ok());
    }

    #[test]
    fn events_go_to_the_audience_and_to_no_other_universe() {
        let hub = ConnectionHub::default();
        let mut own = hub.register(&player("1"), "", 8).unwrap();
        let mut other = hub.register(&player("2"), "", 8).unwrap();
        let mut abroad = player("1");
        abroad.universe_id = Some(8);
        let mut abroad = hub.register(&abroad, "", 8).unwrap();
        hub.deliver(vec![hint(1, 7, 1, "fleet.changed")], 8);
        assert_eq!(received(&mut own), ["fleet.changed"]);

        hub.deliver(vec![chat(2, Some(vec![1]), vec![])], 8);
        assert_eq!(received(&mut own).len(), 1);
        assert!(received(&mut other).is_empty());

        hub.deliver(vec![chat(3, None, vec![1])], 8);
        assert!(received(&mut own).is_empty());
        assert_eq!(received(&mut other).len(), 1);
        hub.deliver(vec![chat(4, Some(vec![1, 2]), vec![2])], 8);
        assert_eq!(received(&mut own).len(), 1);
        assert!(received(&mut other).is_empty());
        assert!(received(&mut abroad).is_empty());

        hub.unsubscribe(own.id, "u:7:chat:3", 8).unwrap();
        hub.deliver(vec![chat(5, None, vec![])], 8);
        assert!(received(&mut own).is_empty());
    }

    #[test]
    fn a_flood_becomes_one_hint_and_checks_are_never_shown() {
        let hub = ConnectionHub::default();
        let mut own = hub.register(&player("1"), "", 8).unwrap();
        let events = (1..100)
            .map(|id| hint(id, 7, 1, "fleet.changed"))
            .chain([hint(100, 7, 1, SESSION_CHECK)])
            .collect();
        hub.deliver(events, 8);
        assert_eq!(received(&mut own), ["state.changed"]);
        assert_eq!(own.control.borrow().checks, 1);

        let mut twice = vec![
            hint(1, 7, 1, "fleet.changed"),
            hint(2, 7, 1, "moon.changed"),
        ];
        let mut repeated = twice[0].clone();
        repeated.id = 3;
        twice.push(repeated);
        hub.deliver(twice, 8);
        assert_eq!(received(&mut own), ["moon.changed", "fleet.changed"]);

        hub.deliver((1..100).map(|id| chat(id, None, vec![])).collect(), 8);
        assert_eq!(received(&mut own), ["chat.changed"]);
    }

    #[test]
    fn the_same_id_elsewhere_is_somebody_else() {
        let hub = ConnectionHub::default();
        let here = hub.register(&player("1"), "", 8).unwrap();
        let mut abroad = player("1");
        abroad.universe_id = Some(8);
        let there = hub.register(&abroad, "", 8).unwrap();
        let checks = |handle: &ConnectionHandle| handle.control.borrow().checks;
        hub.deliver(vec![hint(1, 7, 1, SESSION_CHECK)], 8);
        assert_eq!((checks(&here), checks(&there)), (1, 0));
        // A merge took the account from universe 8 to 9.
        let mut moved = hint(2, 9, 1, SESSION_CHECK);
        moved.content = LiveContent::Hint(serde_json::json!({ "universeId": 8 }));
        hub.deliver(vec![moved], 8);
        assert_eq!((checks(&here), checks(&there)), (1, 1));
    }

    #[test]
    fn a_whole_universe_is_told_once() {
        let hub = ConnectionHub::default();
        let mut own = hub.register(&player("1"), "", 8).unwrap();
        let mut abroad = player("2");
        abroad.universe_id = Some(8);
        let mut abroad = hub.register(&abroad, "", 8).unwrap();
        let mut event = hint(1, 7, 1, "universe.changed");
        event.audience = LiveAudience::Universe { universe_id: 7 };
        hub.deliver(vec![event], 8);
        assert_eq!(received(&mut own), ["universe.changed"]);
        assert_eq!(own.control.borrow().spread_checks, 1);
        assert!(received(&mut abroad).is_empty());
        assert_eq!(abroad.control.borrow().spread_checks, 0);
    }

    #[test]
    fn a_stopped_shard_ends_only_its_own_connections() {
        let hub = ConnectionHub::default();
        let here = hub.register(&player("1"), "shard-1", 8).unwrap();
        let mut abroad = player("1");
        abroad.universe_id = Some(8);
        let there = hub.register(&abroad, "shard-2", 8).unwrap();
        hub.close_shard("shard-2", CloseCause::EventsUnavailable);
        assert_eq!(here.control.borrow().close, None);
        assert_eq!(
            there.control.borrow().close,
            Some(CloseCause::EventsUnavailable)
        );
        assert_eq!(hub.active_connections(), 1);
    }

    #[test]
    fn a_player_has_a_limited_number_of_connections() {
        let hub = ConnectionHub::default();
        let handles = (0..MAX_CONNECTIONS_PER_PLAYER)
            .map(|_| hub.register(&player("1"), "", 1).unwrap())
            .collect::<Vec<_>>();
        assert!(hub.register(&player("1"), "", 1).is_none());
        assert!(hub.register(&player("2"), "", 1).is_some());
        hub.remove(handles[0].id);
        assert!(hub.register(&player("1"), "", 1).is_some());
    }
}
