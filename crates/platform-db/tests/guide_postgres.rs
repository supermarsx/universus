//! The guides say what the database says (UIX-031).

use std::collections::{BTreeMap, BTreeSet};

use game_guide::{Source, EXPEDITIONS, FACTS, POSITIONS, TEMPERATURE_RANGE};
use platform_testkit::TestDatabase;

#[tokio::test]
async fn the_player_guide_shows_the_shipped_settings() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let defaults: BTreeMap<String, String> = client
        .query(
            "SELECT parameter_key, default_value::TEXT FROM config_parameters",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    let mut wrong = Vec::new();
    for fact in FACTS {
        let Source::Setting(key, scale) = fact.source else {
            continue;
        };
        let shipped = defaults
            .get(key)
            .and_then(|value| value.trim_matches('"').parse::<f64>().ok())
            .map(|value| value * scale);
        if !shipped.is_some_and(|value| (value - fact.value).abs() < 1e-9) {
            wrong.push(format!(
                "{} says {}, {key} is {shipped:?}",
                fact.name, fact.value
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    let outcomes: BTreeMap<String, i32> =
        serde_json::from_str(&defaults["fleet.expedition_outcomes"]).unwrap();
    let told: BTreeMap<String, i32> = EXPEDITIONS
        .iter()
        .map(|(name, chance)| (name.to_string(), *chance))
        .collect();
    assert_eq!(told, outcomes);
}

/// Many planets of every position stay within the ranges of the guide and come
/// close to both ends of them.
#[tokio::test]
async fn the_player_guide_shows_the_planets_of_the_database() {
    let db = TestDatabase::create().await;
    let rows = db
        .client()
        .await
        .query(
            "SELECT place, MIN(hottest), MAX(hottest), MIN(fields), MAX(fields)
             FROM generate_series(1, 15) AS place, generate_series(1, 4000) AS id,
                  LATERAL planet_traits(1, id, 1, 1, place, FALSE)
             GROUP BY place ORDER BY place",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(rows.len(), POSITIONS.len());
    for (row, (coolest, fewest, most)) in rows.iter().zip(POSITIONS) {
        let place: i32 = row.get(0);
        assert_eq!(
            (row.get::<_, i32>(1), row.get::<_, i32>(2)),
            (coolest, coolest + TEMPERATURE_RANGE),
            "temperature at {place}"
        );
        assert_eq!(
            (row.get::<_, i32>(3), row.get::<_, i32>(4)),
            (fewest, most),
            "fields at {place}"
        );
    }
}

/// The table of roles in `docs/moderator-guide/roles.md`, line by line.
#[tokio::test]
async fn the_moderator_guide_shows_the_rights_of_the_roles() {
    const ROLES: [&str; 5] = [
        "mod",
        "super_mod",
        "game_master",
        "super_game_master",
        "support",
    ];
    /// The first words of a line, and the right behind it.
    const LINES: [(&str, &str); 10] = [
        ("Find players", "user:read"),
        ("Read reports and anti-cheat cases", "reports:read"),
        ("Read reported messages", "content:moderate"),
        ("Warn", "user:warn"),
        ("Mute", "user:mute"),
        ("Take a case", "reports:write"),
        ("Confirm or dismiss a finding", "reports:write"),
        ("Ban", "user:ban"),
        ("Decide appeals", "user:ban"),
        ("Email address", "user:personal"),
    ];
    let db = TestDatabase::create().await;
    let held: BTreeSet<(String, String)> = db
        .client()
        .await
        .query(
            "SELECT roles.name, permissions.name FROM role_permissions
             JOIN roles ON roles.id = role_id
             JOIN permissions ON permissions.id = permission_id",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    let guide = include_str!("../../../docs/moderator-guide/roles.md");
    for (words, right) in LINES {
        let line = guide
            .lines()
            .find(|line| line.starts_with(&format!("| {words}")))
            .unwrap_or_else(|| panic!("no line for {words}"));
        let told: Vec<bool> = line
            .trim_matches('|')
            .split('|')
            .skip(1)
            .map(|cell| cell.trim() == "Yes")
            .collect();
        let rights: Vec<bool> = ROLES
            .iter()
            .map(|role| held.contains(&(role.to_string(), right.to_string())))
            .collect();
        assert_eq!(told, rights, "{words} ({right})");
    }
}
