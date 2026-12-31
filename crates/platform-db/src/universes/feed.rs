//! Public notices visible to the signed-in player. Never expose a staff audit
//! record or targeted event recipient list.
use super::{Database, DbResult, UniverseActor};
use crate::achievements::timed::ELIGIBLE;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

impl Database {
    /// An acknowledgement covers only IDs the client actually saw. Intersect
    /// with the current feed to drop obsolete entries and reject invented IDs.
    pub async fn universe_feed(
        &self,
        actor: UniverseActor,
        acknowledge: Option<&[String]>,
        include_messages: bool,
    ) -> DbResult<Option<Value>> {
        self.universe_feed_with_pins(actor, acknowledge, include_messages, false)
            .await
    }

    pub async fn universe_feed_with_pins(
        &self,
        actor: UniverseActor,
        acknowledge: Option<&[String]>,
        include_messages: bool,
        dismiss: bool,
    ) -> DbResult<Option<Value>> {
        let mut db = self.pool.get().await.map_err(|e| e.to_string())?;
        let tx = db.transaction().await.map_err(|e| e.to_string())?;
        let lock = if acknowledge.is_some() {
            "FOR UPDATE OF account"
        } else {
            ""
        };
        let row = tx
            .query_opt(
                &format!(
                    "SELECT account.universe_feed_seen, w.id, w.announcement_history,
                    fair_play_value(w.id,'code') AS code,
                    fair_play_value(w.id,'language')::int AS language_rule,
                    (SELECT jsonb_agg(n.value - 'playerIds') FROM jsonb_array_elements(w.player_notices) n
                      WHERE n.value->'playerIds' = '[]'::jsonb
                         OR n.value->'playerIds' @> jsonb_build_array(account.id)) AS notices,
                    w.signup_announcement, w.maintenance_notice, w.landing_notice,
                    (SELECT jsonb_agg(upcoming ORDER BY upcoming.launch, upcoming.id) FROM (
                        SELECT u.id, u.name, u.description, unix_seconds(u.launch_at) AS launch
                          FROM universes u
                         WHERE u.id > 0 AND u.state = 'online' AND u.launch_at > statement_timestamp()
                         ORDER BY u.launch_at, u.id LIMIT 50
                    ) upcoming) AS launches,
                    unix_seconds(w.landing_until) AS deadline,
                    unix_seconds(w.maintenance_started_at) AS maintenance_start,
                    (SELECT jsonb_agg(visible ORDER BY visible.starts DESC,visible.id DESC) FROM (
                        SELECT e.id, e.title, e.message, e.starts_at>statement_timestamp() AS upcoming,
                               unix_seconds(e.starts_at) AS starts,
                               NULLIF(unix_seconds(e.ends_at),253402300799) AS ends, e.activation_condition AS condition, e.condition_met AS \"conditionMet\", event_rule_details(e.universe_id,e.rule_overrides) AS rules
                        {ELIGIBLE} AND e.universe_id=$2
                          AND COALESCE(e.announce_at,e.starts_at)<=statement_timestamp()
                        ORDER BY CASE WHEN e.starts_at>statement_timestamp() THEN e.announce_at
                                      ELSE e.starts_at END DESC,e.id DESC LIMIT 100
                    ) visible) AS events
             FROM users account JOIN universes w ON w.id=account.universe_id
             WHERE account.id=$1 AND w.id=$2 AND account.privacy_erased_at IS NULL
             {lock}"
                ),
                &[&actor.user_id, &actor.universe_id],
            )
            .await
            .map_err(|e| e.to_string())?;
        let Some(row) = row else {
            return Ok(None);
        };
        let universe: i64 = row.get("id");
        let mut items = Vec::new();
        let events: Option<Value> = row.get("events");
        let mut add = |kind: &str,
                       title: &Value,
                       message: &Value,
                       start: &Value,
                       end: &Value,
                       version: &Value,
                       changes: Option<&Value>| {
            if kind != "launch"
                && message.as_str().is_none_or(|s| s.trim().is_empty())
                && !message.as_object().is_some_and(|m| {
                    m.values()
                        .any(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
                })
            {
                return;
            }
            let key = json!([universe, kind, title, message, start, end, version]);
            let id = format!("{:x}", Sha256::digest(key.to_string().as_bytes()));
            let mut item = json!({"id":id,"kind":kind,"title":title,"message":message,
                              "startsAt":start,"endsAt":end});
            if let Some(event) = changes {
                item["ruleChanges"] = event["rules"].clone();
                item["condition"] = event["condition"].clone();
                item["conditionMet"] = event["conditionMet"].clone();
            }
            items.push(item);
        };
        let null = Value::Null;
        for notice in row
            .get::<_, Value>("announcement_history")
            .as_array()
            .into_iter()
            .flatten()
        {
            add(
                "announcement",
                &null,
                &notice["message"],
                &notice["startsAt"],
                &null,
                &notice["version"],
                None,
            );
        }
        // Derive notices from public schedules. Moving the date invalidates
        // earlier acknowledgements and cancellation removes the notice.
        let launches: Option<Value> = row.get("launches");
        for world in launches
            .as_ref()
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            add(
                "launch",
                &world["name"],
                &world["description"],
                &null,
                &world["launch"],
                &world["id"],
                None,
            );
        }
        for event in events
            .as_ref()
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            // Acknowledging a preview must not mark the live event as read.
            add(
                if event["upcoming"] == true {
                    "upcoming"
                } else {
                    "event"
                },
                &event["title"],
                &event["message"],
                &event["starts"],
                &event["ends"],
                &event["id"],
                Some(event),
            );
        }
        if let Some(deadline) = row.get::<_, Option<i64>>("deadline") {
            add(
                "merge",
                &null,
                &row.get::<_, Option<Value>>("landing_notice")
                    .unwrap_or_default(),
                &null,
                &json!(deadline),
                &null,
                None,
            );
        }
        if let Some(message) = row.get::<_, Option<Value>>("maintenance_notice") {
            add(
                "maintenance",
                &null,
                &message,
                &json!(row.get::<_, Option<i64>>("maintenance_start")),
                &null,
                &null,
                None,
            );
        }
        add(
            "signup",
            &null,
            &json!(row.get::<_, String>("signup_announcement")),
            &null,
            &null,
            &null,
            None,
        );
        let notices: Option<Value> = row.get("notices");
        for notice in notices
            .as_ref()
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let key = json!([universe, "notice", notice["id"]]);
            let id = format!("{:x}", Sha256::digest(key.to_string().as_bytes()));
            items.push(
                json!({"id":id, "kind":"announcement", "message":notice["text"],
                "startsAt":notice["createdAt"], "mode":notice["mode"]}),
            );
        }
        items.sort_by_key(|item| std::cmp::Reverse(item["startsAt"].as_i64()));
        let prior: Vec<String> = row.get("universe_feed_seen");
        let seen: BTreeSet<_> = prior
            .iter()
            .chain(acknowledge.unwrap_or_default())
            .map(String::as_str)
            .collect();
        let mut retained = Vec::new();
        let mut pins = Vec::new();
        for item in &mut items {
            let id = item["id"].as_str().expect("feed id");
            let close = item["mode"] == "dismissible";
            let fixed = item["mode"] == "fixed";
            let dismissed = format!("pin:{id}");
            if close
                && (seen.contains(dismissed.as_str())
                    || (dismiss && acknowledge.unwrap_or_default().iter().any(|a| a == id)))
            {
                retained.push(dismissed);
            } else if close || fixed {
                pins.push(json!({"id":id,"message":item["message"],"dismissible":close}));
            }
            let read = seen.contains(id);
            if read {
                retained.push(id.to_owned());
            }
            item["unread"] = json!(!read);
        }
        if acknowledge.is_some() && retained != prior {
            tx.execute(
                "UPDATE users SET universe_feed_seen=$2 WHERE id=$1",
                &[&actor.user_id, &retained],
            )
            .await
            .map_err(|e| e.to_string())?;
        }
        tx.commit().await.map_err(|e| e.to_string())?;
        let mut data = json!({"unread":items.iter().filter(|item| item["unread"] == true).count()});
        if !pins.is_empty() {
            data["pins"] = Value::Array(pins);
        }
        if include_messages {
            data["announcements"] = Value::Array(items);
            data["conduct"] = json!(row.get::<_, Option<String>>("code"));
            data["languageRule"] = json!(row.get::<_, Option<i32>>("language_rule"));
        }
        Ok(Some(data))
    }
}
