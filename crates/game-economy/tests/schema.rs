//! Compares the rules table with the real migration files.
//!
//! Units and building levels are whole-number columns that start at 0. Every
//! such column of `planets` and `moons` must be in the table or be listed below
//! as something else, so a migration that adds a unit the table lacks fails
//! here instead of being ignored by the game.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use game_economy::{Building, Location, Technology, Unit, UnitClass};

/// Whole-number columns starting at 0 that are neither units nor buildings.
/// Add a new counter here when a migration introduces one.
const OTHER_COUNTERS: &[&str] = &[
    "energy",
    "metal",
    "crystal",
    "deuterium",
    "used_fields",
    "nearby_debris_count",
    "daily_scan_count",
    "metal_uncounted",
    "crystal_uncounted",
    "deuterium_uncounted",
];

fn migrations() -> String {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../database/sql/steps");
    let mut files: Vec<_> = std::fs::read_dir(&folder)
        .unwrap_or_else(|error| panic!("{}: {error}", folder.display()))
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "sql"))
        .collect();
    // A later migration can replace a constraint. Step 336 comes after 55.
    files.sort_by_key(|path| {
        path.file_name()
            .unwrap()
            .to_string_lossy()
            .split('_')
            .next()
            .unwrap()
            .parse::<u32>()
            .expect("numbered migration")
    });
    assert!(!files.is_empty());
    files
        .iter()
        .flat_map(|path| {
            std::fs::read_to_string(path)
                .unwrap()
                .lines()
                .map(|line| line.split("--").next().unwrap().to_string())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>()
        .join("\n")
        .to_ascii_lowercase()
}

/// All columns that any migration gives `table`, with whether each is a
/// whole-number column that starts at 0.
fn columns(sql: &str, table: &str) -> BTreeMap<String, bool> {
    let words = |text: &str| {
        text.split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let is_counter = |definition: &[String]| {
        let has_type = definition
            .get(1)
            .is_some_and(|kind| ["integer", "int", "bigint", "smallint"].contains(&kind.as_str()));
        has_type
            && definition
                .windows(2)
                .any(|pair| pair[0] == "default" && pair[1].trim_end_matches(',') == "0")
    };
    let mut found = BTreeMap::new();
    let create = format!("create table if not exists {table} (");
    for (start, _) in sql.match_indices(&create) {
        let mut depth = 1;
        let mut item = String::new();
        for character in sql[start + create.len()..].chars() {
            match character {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            if depth == 0 || (depth == 1 && character == ',') {
                if let Some(first) = words(&item).first() {
                    let keyword = first.split('(').next().unwrap();
                    if !["constraint", "unique", "primary", "foreign", "check"].contains(&keyword) {
                        found.insert(first.clone(), is_counter(&words(&item)));
                    }
                }
                item.clear();
            } else {
                item.push(character);
            }
            if depth == 0 {
                break;
            }
        }
    }
    for statement in sql.split(';') {
        let words = words(statement);
        let Some(at) = words.windows(2).position(|pair| pair == ["alter", "table"]) else {
            continue;
        };
        let rest: Vec<_> = words[at + 2..]
            .iter()
            .skip_while(|word| ["if", "exists", "only"].contains(&word.as_str()))
            .collect();
        if rest.first().is_none_or(|name| *name != table) {
            continue;
        }
        for (index, pair) in rest.windows(2).enumerate() {
            if *pair[0] == "add" && *pair[1] == "column" {
                let definition: Vec<String> = rest[index + 2..]
                    .iter()
                    .skip_while(|word| ["if", "not", "exists"].contains(&word.as_str()))
                    .take_while(|word| word.as_str() != "add")
                    .map(|word| word.to_string())
                    .collect();
                found.insert(definition[0].clone(), is_counter(&definition));
            }
        }
    }
    found
}

#[test]
fn no_unit_or_building_in_the_schema_is_missing_from_the_table() {
    let sql = migrations();
    for (table, location) in [("planets", Location::Planet), ("moons", Location::Moon)] {
        let columns = columns(&sql, table);
        let units: BTreeSet<&str> = Unit::ALL.iter().map(|unit| unit.key()).collect();
        let buildings: BTreeSet<&str> = Building::ALL
            .iter()
            .filter_map(|building| building.column(location))
            .collect();
        let unknown: Vec<_> = columns
            .iter()
            .filter(|(_, is_counter)| **is_counter)
            .map(|(column, _)| column.as_str())
            .filter(|column| {
                !units.contains(column)
                    && !buildings.contains(column)
                    && !OTHER_COUNTERS.contains(column)
            })
            .collect();
        assert!(
            unknown.is_empty(),
            "{table} has counters that are not in the unit or building table: {unknown:?}"
        );

        // The other direction, which also proves the parser saw the columns.
        for building in &buildings {
            assert!(columns.contains_key(*building), "{table} lacks {building}");
        }
        for unit in Unit::ALL {
            if location == Location::Moon && *unit == Unit::Excavator {
                assert!(!columns.contains_key(unit.key()));
            } else if unit.class() != UnitClass::Missile {
                assert!(columns.contains_key(unit.key()), "{table} lacks {unit}");
            }
        }
    }
}

#[test]
fn an_added_unit_column_would_be_noticed() {
    let sql = "alter table planets add column if not exists reaper bigint not null default 0,
               add column note text;";
    let columns = columns(sql, "planets");
    assert_eq!(columns.get("reaper"), Some(&true));
    assert_eq!(columns.get("note"), Some(&false));
}

#[test]
fn every_ship_a_fleet_row_may_hold_is_a_mobile_ship() {
    let sql = migrations();
    let start = sql
        .rfind("constraint fleet_mission_ships_type_valid")
        .expect("fleet ship constraint");
    let list = &sql[start..start + sql[start..].find("))").unwrap()];
    let names: BTreeSet<&str> = list.split('\'').skip(1).step_by(2).collect();
    let mobile: BTreeSet<&str> = Unit::ALL
        .iter()
        .filter(|unit| unit.spec().is_mobile())
        .map(|unit| unit.key())
        .collect();
    assert_eq!(names, mobile);
}

#[test]
fn research_columns_and_technologies_are_the_same_set() {
    let mut columns = columns(&migrations(), "research");
    columns.remove("user_id");
    columns.remove("created_at");
    let technologies: BTreeSet<String> = Technology::ALL
        .iter()
        .map(|technology| technology.column().to_string())
        .collect();
    let columns: BTreeSet<String> = columns.into_keys().collect();
    assert_eq!(columns, technologies);
}
