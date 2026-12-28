//! The migrated schema is the only schema (DAT-004, DAT-006, ARC-006).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[path = "../src/paging.rs"]
mod paging;

use game_economy::{Building, Location, Technology, Unit, UnitClass};
use platform_db::{
    active_chat_mutes, delete_chat_line, lift_chat_mute, open_reported_chat_line, search_chat_log,
    set_chat_mute, AccountCreateInput, ChatLogSearch, ChatPage, CrossServerMessageCreateInput,
    Database, ScheduledTaskCreateInput, ShardServerUpsert, DATA_INVENTORY,
};
use platform_testkit::TestDatabase;
use tokio_postgres::Client;

const KNOWN_FAILURES: &str = include_str!("schema_contract_known_failures.txt");
/// What services before step 103 created at run time.
const RUNTIME_SCHEMA: &str =
    include_str!("../../../database/tests/fixtures/runtime_schema_before_103.sql");

fn source_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn rust_files(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(directory).expect("source directory") {
        let path = entry.expect("source entry").path();
        if path.is_dir() {
            files.extend(rust_files(&path));
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
    files.sort();
    files
}

struct Literal {
    text: String,
    /// The code just before the literal ends with `format!(`.
    is_template: bool,
    /// Name of the constant it is assigned to.
    constant: Option<String>,
}

/// String literals of a Rust source outside comments and its unit tests.
fn string_literals(source: &str) -> Vec<Literal> {
    let source = source.split("#[cfg(test)]\nmod ").next().unwrap();
    let bytes = source.as_bytes();
    let mut literals = Vec::new();
    let mut code = String::new();
    let mut at = 0;
    while at < bytes.len() {
        let rest = &source[at..];
        if rest.starts_with("//") {
            at += rest.find('\n').unwrap_or(rest.len());
        } else if rest.starts_with("'\"'") || rest.starts_with("'\\\"'") {
            at += rest[1..].find('\'').unwrap() + 2;
        } else if rest.starts_with("r\"") || rest.starts_with("r#") {
            let hashes = rest[1..].bytes().take_while(|byte| *byte == b'#').count();
            let open = 1 + hashes;
            if rest.as_bytes().get(open) != Some(&b'"') {
                at += open;
                continue;
            }
            let close = format!("\"{}", "#".repeat(hashes));
            let end = rest[open + 1..].find(&close).expect("raw string end");
            push_literal(
                &mut literals,
                &code,
                rest[open + 1..open + 1 + end].to_string(),
            );
            at += open + 1 + end + close.len();
        } else if let Some(body) = rest.strip_prefix('"') {
            let mut text = String::new();
            let mut characters = body.char_indices();
            let end = loop {
                match characters.next().expect("string end") {
                    (index, '"') => break index,
                    (_, '\\') => match characters.next().expect("escape").1 {
                        'n' => text.push('\n'),
                        '0' => text.push('0'),
                        '\n' => {
                            let mut ahead = characters.clone();
                            while ahead.next().is_some_and(|(_, next)| next.is_whitespace()) {
                                characters.next();
                            }
                        }
                        other => text.push(other),
                    },
                    (_, other) => text.push(other),
                }
            };
            push_literal(&mut literals, &code, text);
            at += end + 2;
        } else {
            let character = rest.chars().next().unwrap();
            code.push(character);
            at += character.len_utf8();
        }
    }
    literals
}

fn push_literal(literals: &mut Vec<Literal>, code: &str, text: String) {
    let before = code.trim_end();
    let constant = before
        .rsplit_once("const ")
        .and_then(|(_, tail)| tail.strip_suffix(": &str ="))
        .map(str::to_string);
    literals.push(Literal {
        text,
        is_template: before.ends_with("format!("),
        constant,
    });
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_statement(text: &str) -> bool {
    [
        "SELECT ",
        "INSERT INTO ",
        "UPDATE ",
        "DELETE FROM ",
        "WITH ",
    ]
    .iter()
    .any(|verb| text.starts_with(verb))
}

/// Moves of universes and the copy of the common tables say the same to one table
/// after the other, so no single text can be checked here. The tests in
/// `shard_moves_postgres.rs` run these statements with every table there is.
fn is_about_any_table(file: &str, sql: &str) -> bool {
    file.starts_with("shard_ops/")
        && [
            "public.{",
            "{schema}.",
            "FROM {",
            "FROM ({}) AS child",
            "(ROW({columns})",
        ]
        .iter()
        .any(|table| sql.contains(table))
}

fn is_ddl(text: &str) -> bool {
    let text = one_line(text).to_ascii_uppercase();
    [
        "CREATE TABLE",
        "CREATE INDEX",
        "CREATE UNIQUE INDEX",
        "CREATE TYPE",
        "CREATE SEQUENCE",
        "ALTER TABLE",
        "DROP TABLE",
        "DROP INDEX",
    ]
    .iter()
    .any(|verb| text.contains(&format!("{verb} ")))
}

/// Names of `{name}` and `{}` in a template, without `{{`.
fn placeholders(template: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let template = template.replace("{{", "").replace("}}", "");
    let mut rest = template.as_str();
    while let Some((_, tail)) = rest.split_once('{') {
        let (name, tail) = tail.split_once('}').expect("placeholder end");
        names.insert(name.to_string());
        rest = tail;
    }
    names
}

/// Groups of values that the code puts into templates. A placeholder must fit
/// with every member of at least one group.
fn substitution_groups() -> Vec<Vec<String>> {
    let texts = |values: &[&str]| values.iter().map(|value| value.to_string()).collect();
    let units = |wanted: fn(&Unit) -> bool| {
        Unit::ALL
            .iter()
            .filter(|unit| wanted(unit))
            .map(|unit| unit.key().to_string())
            .collect::<Vec<_>>()
    };
    vec![
        texts(&["planets", "moons"]),
        texts(&["construction_queue", "shipyard_queue", "research_queue"]),
        texts(&["construction_queue", "shipyard_queue"]),
        texts(&["research_queue"]),
        texts(&["planets"]),
        units(|unit| unit.class() == UnitClass::Ship),
        units(|unit| unit.class() == UnitClass::Defence),
        Building::ALL
            .iter()
            .filter_map(|building| building.column(game_economy::tech::Location::Planet))
            .map(str::to_string)
            .collect(),
        Technology::ALL
            .iter()
            .map(|tech| tech.column().to_string())
            .collect(),
        texts(&["economy_score", "research_score", "military_score"]),
        texts(&["economy", "research", "military"]),
        texts(&["", "FOR UPDATE OF q"]),
        // Cursor order for chat history and reconnects.
        texts(&["ASC", "DESC"]),
        SITE_ORDERS
            .iter()
            .map(|(file, name)| constant(file, name))
            .collect(),
        // Whole queries that a template extends.
        texts(&["SELECT * FROM planets"]),
        texts(&["SELECT * FROM fleets"]),
        // Generated column and assignment lists.
        texts(&["0 AS generated"]),
        texts(&["0 AS generated,"]),
        texts(&["light_fighter = 0"]),
        // The privacy erasure works from a list of tables.
        texts(&["notifications", "chat_restrictions", "fleets"]),
        texts(&["fleets", "planets", "research_queue"]),
        texts(&["user_id"]),
        // What goes with a privacy request.
        texts(&["privacy_outbox", "privacy_request_events", "privacy_export_artifacts"]),
        // Rankings: the two histories with their keys, an order, and lists with
        // one value for each of the four categories.
        texts(&["player_ranking_history", "alliance_ranking_history"]),
        texts(&["user_id", "alliance_id"]),
        texts(&["SELECT user_id AS id, 1::BIGINT AS rank FROM ranked_accounts WHERE universe_id = $1"]),
        vec![["total", "economy", "research", "military"].map(|key| format!(
            "ROW_NUMBER() OVER (PARTITION BY universe_id ORDER BY {key}_score DESC, {key}_reached_at, id)"
        )).join(", ")],
        vec![["total", "economy", "research", "military"].map(|key| format!(
            "SUM(score.{key}_score)::BIGINT AS {key}_score, MAX(score.{key}_reached_at) AS {key}_reached_at"
        )).join(", ")],
    ]
}

/// The conditions for pages that a file puts into its lists, one group for each
/// call of `older_than` and `newer_than`.
fn page_conditions(source: &str) -> Vec<Vec<String>> {
    let mut found = Vec::new();
    for (name, build) in [
        (
            "older_than(",
            paging::older_than as fn(&str, &str, &str, &str) -> String,
        ),
        ("newer_than(", paging::newer_than),
    ] {
        for (at, _) in source.match_indices(name) {
            let call = source[at + name.len()..].split(')').next().unwrap();
            let words: Vec<_> = call.split('"').skip(1).step_by(2).collect();
            let [table, row, time, cursor] = words[..] else {
                panic!("{name} is not called with four texts: {call}");
            };
            found.push(vec![one_line(&build(table, row, time, cursor))]);
        }
    }
    found
}

const QUEUE_FILE: &str = "gameplay/queue.rs";

/// These hold conditions and templates that only make sense together. The
/// statements put together from them are prepared instead, for every table.
const INVENTORY_FILES: [&str; 2] = ["privacy/inventory.rs", "privacy/inventory_tables.rs"];

async fn refused_inventory_statements(client: &Client) -> (usize, Vec<String>) {
    let mut statements = Vec::new();
    for table in DATA_INVENTORY {
        statements.extend(table.export_sql().map(|(_, sql)| sql));
        statements.extend(table.erase_sql());
        if let Some(rule) = table.retention_rule() {
            statements.extend([rule.count_sql(), rule.remove_sql()]);
        }
    }
    let mut refused = Vec::new();
    for sql in &statements {
        if let Err(error) = client.prepare(sql).await {
            refused.push(format!(
                "inventory: {}\n    {}",
                describe(&error),
                one_line(sql)
            ));
        }
    }
    (statements.len(), refused)
}

/// What `gameplay/queue.rs` puts into its templates for one queue. The values
/// belong together, so they are checked together, as the code combines them.
struct QueueValues {
    table: &'static str,
    named: [(&'static str, &'static str); 7],
    /// Constant with the query's tables.
    source: &'static str,
    /// Constants that restrict it to one planet or moon, with their file.
    sites: &'static [(&'static str, &'static str)],
}

const SITE_FILE: &str = "gameplay/site.rs";
const SITE_ORDERS: &[(&str, &str)] = &[(SITE_FILE, "PLANET_ORDERS"), (SITE_FILE, "MOON_ORDERS")];

/// The text of a string constant in a source file.
fn constant(file: &str, name: &str) -> String {
    let source = std::fs::read_to_string(source_dir().join(file))
        .unwrap()
        .replace("\r\n", "\n");
    string_literals(&source)
        .into_iter()
        .find(|literal| literal.constant.as_deref() == Some(name))
        .map(|literal| one_line(&literal.text))
        .unwrap_or_else(|| panic!("{file} has no constant {name}"))
}

fn queue_values() -> [QueueValues; 3] {
    let shipyard_due = "LEAST(q.end_time, q.next_unit_at)";
    [
        (
            [
                "construction_queue",
                "q.building_type",
                "q.level",
                "1::BIGINT",
                "0::BIGINT",
                "q.end_time",
            ],
            "BUILDING_SOURCE",
            SITE_ORDERS,
        ),
        (
            [
                "research_queue",
                "q.research_type",
                "q.level",
                "1::BIGINT",
                "0::BIGINT",
                "q.end_time",
            ],
            "RESEARCH_SOURCE",
            &[(QUEUE_FILE, "PLANET_RESEARCH")],
        ),
        (
            [
                "shipyard_queue",
                "q.unit_type",
                "NULL::INTEGER",
                "q.quantity",
                "q.delivered_quantity",
                shipyard_due,
            ],
            "SHIPYARD_SOURCE",
            SITE_ORDERS,
        ),
    ]
    .map(
        |([table, item, level, quantity, delivered, due_at], source, sites)| QueueValues {
            table,
            named: [
                ("table", table),
                ("item", item),
                ("item_column", item),
                ("level", level),
                ("quantity", quantity),
                ("delivered", delivered),
                ("due_at", due_at),
            ],
            source,
            sites,
        },
    )
}

/// Like `check_template`, for the statements of the order queues. Each is
/// prepared for every queue, on planets and on moons.
async fn check_queue_template(client: &Client, template: &str) -> Option<String> {
    for QueueValues {
        table,
        named,
        source,
        sites,
    } in queue_values()
    {
        // No research waits, so nothing looks for a stranded one.
        if template.contains("active.location_type") && table == "research_queue" {
            continue;
        }
        let mut sql = template.to_string();
        // Demolition is a projected flag for staff and an extra busy-site
        // condition for order admission. Only the construction queue has it.
        let demolition = match (table, sql.contains("$2{demolition}")) {
            ("construction_queue", true) => " OR q.is_demolition",
            ("construction_queue", false) => "q.is_demolition",
            (_, true) => "",
            (_, false) => "FALSE",
        };
        sql = sql.replace("{demolition}", demolition);
        // Closing an order writes the delivered units of the shipyard only.
        if sql.contains("SET {delivered} status") {
            let assignment = match table {
                "shipyard_queue" => "delivered_quantity = 1,",
                _ => "",
            };
            sql = sql.replace("{delivered}", assignment);
        }
        sql = sql.replacen("{}", table, 1);
        for (name, value) in named {
            sql = sql.replace(&format!("{{{name}}}"), value);
        }
        sql = sql.replace("{source}", &constant(QUEUE_FILE, source));
        for (file, name) in sites {
            for site_table in ["planets", "moons"] {
                let sql = sql
                    .replace("{here}", &constant(file, name))
                    .replace("{site_table}", site_table);
                if let Err(error) = client.prepare(&sql).await {
                    return Some(describe(&error));
                }
            }
        }
    }
    None
}

/// The site determines its queue predicate, building columns, linked
/// research and lifetime. Check each site's combination as a unit.
async fn check_site_template(
    client: &Client,
    template: &str,
    literals: &[Literal],
) -> Option<String> {
    let fragment = |prefix: &str| {
        literals
            .iter()
            .find(|literal| literal.text.starts_with(prefix))
            .map(|literal| one_line(&literal.text))
            .unwrap_or_else(|| panic!("missing demolition query fragment: {prefix}"))
    };
    for (table, orders, location) in [
        ("planets", "PLANET_ORDERS", Location::Planet),
        ("moons", "MOON_ORDERS", Location::Moon),
    ] {
        let mut sql = template
            .replace("{here}", &constant(SITE_FILE, orders))
            .replace("{table}", table);
        if sql.contains("{columns}") {
            let columns = Building::ALL
                .iter()
                .filter_map(|building| {
                    let column = building.column(location)?;
                    Some(format!("WHEN '{}' THEN s.{column}", building.key()))
                })
                .collect::<Vec<_>>()
                .join(" ");
            sql = sql.replace("{columns}", &columns);
        } else {
            let (research, alive) = match location {
                Location::Planet => (
                    fragment("EXISTS (SELECT 1 FROM research_queue"),
                    String::new(),
                ),
                Location::Moon => (fragment("FALSE"), fragment("AND destroyed_at IS NULL")),
            };
            sql = sql
                .replace("{research}", &research)
                .replace("{alive}", &alive);
        }
        if let Err(error) = client.prepare(&sql).await {
            return Some(format!("{table}: {}", describe(&error)));
        }
    }
    None
}

/// Prepare both reads and locks, with every optional building level.
async fn check_production_template(client: &Client, template: &str) -> Option<String> {
    let mut levels = vec![String::new()];
    if template.contains("{level}") {
        levels.extend(Building::ALL.iter().filter_map(|building| {
            let column = building.column(Location::Planet)?;
            Some(format!("COALESCE(p.{column}, 0) AS current_level,"))
        }));
    }
    for level in levels {
        for lock in [false, true] {
            let sql = template
                .replace("{level}", &level)
                .replace("{clause}", if lock { "FOR SHARE" } else { "" })
                .replace("{lock_clause}", if lock { "FOR UPDATE OF p" } else { "" });
            if let Err(error) = client.prepare(&sql).await {
                return Some(describe(&error));
            }
        }
    }
    None
}

/// `None` if the template fits, or the last error of PostgreSQL.
async fn check_template(client: &Client, template: &str, groups: &[Vec<String>]) -> Option<String> {
    let names = placeholders(template).into_iter().collect::<Vec<_>>();
    assert!(
        names.len() <= 3,
        "too many placeholders to try every combination, list their values \
         together as in queue_values(): {template}"
    );
    let mut last_error = String::new();
    let mut choice = vec![0_usize; names.len()];
    loop {
        let fill = |member: usize| {
            let mut sql = template.to_string();
            for (name, group) in names.iter().zip(&choice) {
                let group = &groups[*group];
                sql = sql.replace(&format!("{{{name}}}"), &group[member % group.len()]);
            }
            sql.replace("{{", "{").replace("}}", "}")
        };
        let members = choice
            .iter()
            .map(|group| groups[*group].len())
            .max()
            .unwrap_or(1);
        let mut fits = true;
        for member in 0..members {
            if let Err(error) = client.prepare(&fill(member)).await {
                last_error = describe(&error);
                fits = false;
                break;
            }
        }
        if fits {
            return None;
        }
        let Some(position) = choice.iter().position(|group| group + 1 < groups.len()) else {
            return Some(last_error);
        };
        choice[position] += 1;
        choice[..position].fill(0);
    }
}

fn describe(error: &tokio_postgres::Error) -> String {
    error
        .as_db_error()
        .map_or_else(|| error.to_string(), |error| error.message().to_string())
}

/// The tables that exist only while a restored database is settled, made by the
/// same statements as then: the marks of the restore, a copy of each table for
/// the rows of the lost database, and what is derived from those.
async fn create_recovery_tables(client: &Client, sources: &[(String, Vec<Literal>)]) {
    let path = "../../database/scripts/backup/mark-restored.sql";
    let marks = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap();
    let from = marks.find("CREATE SCHEMA").unwrap();
    let to = marks.find("TRUNCATE").unwrap();
    client.batch_execute(&marks[from..to]).await.unwrap();
    let path = "../../database/scripts/backup/restore-server.sh";
    let script = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap();
    let from = script
        .find("CREATE TABLE IF NOT EXISTS universus_recovery.reached")
        .unwrap();
    let statement = script[from..].split(';').next().unwrap();
    client.batch_execute(statement).await.unwrap();
    client
        .batch_execute(
            "DO $$ DECLARE name TEXT; BEGIN
                FOR name IN SELECT table_name FROM information_schema.tables
                            -- Recovery builds this projection explicitly on a
                            -- backup predating gifts, in the statements below.
                            WHERE table_schema = 'public' AND table_name <> 'payment_gifts' LOOP
                    EXECUTE format('CREATE TEMP TABLE %I AS SELECT * FROM public.%I WITH NO DATA',
                                   'lost_' || name, name);
                END LOOP;
             END $$",
        )
        .await
        .unwrap();
    let mut made = 0;
    for (_, literals) in sources
        .iter()
        .filter(|(file, _)| file.starts_with("recovery"))
    {
        for literal in literals {
            if literal.text.starts_with("CREATE TEMP TABLE") && !literal.is_template {
                let kept = literal.text.replace(" ON COMMIT DROP", "");
                client.batch_execute(&kept).await.unwrap();
                made += 1;
            }
        }
    }
    assert_eq!(made, 4, "statements that make tables for a recovery");
}

#[tokio::test]
async fn arc_006_every_statement_prepares_against_the_migrated_schema() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let groups = substitution_groups();
    let mut pages = BTreeMap::new();
    let sources = rust_files(&source_dir())
        .into_iter()
        .map(|path| {
            let name = path
                .strip_prefix(source_dir())
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let source = std::fs::read_to_string(&path)
                .unwrap()
                .replace("\r\n", "\n");
            if name != "paging.rs" {
                pages.insert(name.clone(), page_conditions(&source));
            }
            (name, string_literals(&source))
        })
        .collect::<Vec<_>>();
    create_recovery_tables(&client, &sources).await;
    let mut known = KNOWN_FAILURES
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|line| {
            let fields = line.splitn(3, " | ").collect::<Vec<_>>();
            let [file, gap, statement] = fields[..] else {
                panic!("malformed known failure: {line}");
            };
            assert!(gap.contains('-'), "known failure without a gap: {line}");
            (file, statement, false)
        })
        .collect::<Vec<_>>();

    let (mut checked, mut unexpected) = refused_inventory_statements(&client).await;
    assert!(checked > 400, "only {checked} statements of the inventory");
    checked = 0;
    for (file, literals) in &sources {
        if INVENTORY_FILES.contains(&file.as_str()) {
            continue;
        }
        let mut groups = groups.clone();
        groups.extend(pages.get(file).cloned().unwrap_or_default());
        for literal in literals {
            let mut sql = one_line(&literal.text);
            if literal.is_template {
                if file == "universes/feed.rs" && sql.contains("{ELIGIBLE}") {
                    sql = sql
                        .replace("{ELIGIBLE}", &constant("achievements/timed.rs", "ELIGIBLE"))
                        .replace("{lock}", "FOR UPDATE OF account");
                }
                if file == "achievements.rs" && sql.contains("{population}") {
                    let active = constant("leaderboard.rs", "ACTIVE_PLAYER");
                    let human = constant("leaderboard.rs", "HUMAN_PLAYER");
                    sql = sql.replace("{population}", &format!("{active} AND {human}"));
                }
                for other in literals {
                    if let Some(constant) = &other.constant {
                        sql = sql.replace(&format!("{{{constant}}}"), &one_line(&other.text));
                    }
                }
            }
            let extends_query = literal.is_template && sql.starts_with("{} WHERE ");
            if !is_statement(&sql) && !extends_query {
                continue;
            }
            if literal.is_template && is_about_any_table(file, &sql) {
                continue;
            }
            checked += 1;
            let failure = if literal.is_template && file == QUEUE_FILE {
                check_queue_template(&client, &sql).await
            } else if literal.is_template
                && file == "admin/players.rs"
                && sql.contains("{player_key}")
            {
                let keys: Vec<_> = literals
                    .iter()
                    .filter(|item| {
                        item.constant
                            .as_deref()
                            .is_some_and(|name| name.starts_with("PLAYER_KEY_"))
                    })
                    .map(|item| &item.text)
                    .collect();
                assert_eq!(keys.len(), 10);
                let join = "LEFT JOIN board ON board.user_id = u.id";
                for (direction, comparison) in [("ASC", ">"), ("DESC", "<")] {
                    let descending = direction == "DESC";
                    let rank = if descending {
                        "COALESCE(board.place, 0)"
                    } else {
                        "COALESCE(board.place, 9223372036854775807)"
                    };
                    let place = if descending {
                        "NULLIF(page.ordering, 0)"
                    } else {
                        "NULLIF(page.ordering, 9223372036854775807)"
                    };
                    for key in keys.iter().map(|k| k.as_str()).chain([rank]) {
                        let page = sql
                            .replace("{candidate_join}", if key == rank { join } else { "" })
                            .replace("{page_join}", if key == rank { "" } else { join })
                            .replace("{place}", if key == rank { place } else { "board.place" })
                            .replace("{online_seconds}", "300")
                            .replace("{player_key}", key)
                            .replace("{direction}", direction)
                            .replace("{comparison}", comparison);
                        client
                            .prepare(&page)
                            .await
                            .unwrap_or_else(|e| panic!("player sort {key}: {}", describe(&e)));
                    }
                }
                None
            } else if literal.is_template
                && ((file == "gameplay/demolition.rs" && sql.contains("{research}"))
                    || (file == "gameplay/buildings.rs"
                        && sql.contains("CASE building_type {columns}")))
            {
                check_site_template(&client, &sql, literals).await
            } else if literal.is_template
                && ((file == "gameplay/production.rs" && sql.contains("{clause}"))
                    || (file == "gameplay/settle.rs" && sql.contains("{lock_clause}")))
            {
                check_production_template(&client, &sql).await
            } else if literal.is_template {
                check_template(&client, &sql, &groups).await
            } else {
                client
                    .prepare(&sql)
                    .await
                    .err()
                    .map(|error| describe(&error))
            };
            let Some(error) = failure else { continue };
            match known
                .iter_mut()
                .find(|(known_file, start, _)| known_file == file && sql.starts_with(start))
            {
                Some(entry) => entry.2 = true,
                None => unexpected.push(format!("{file}: {error}\n    {sql}")),
            }
        }
    }
    let queue_source = std::fs::read_to_string(source_dir().join(QUEUE_FILE)).unwrap();
    for QueueValues { named, .. } in queue_values() {
        for (_, value) in named {
            assert!(
                queue_source.contains(&format!("\"{value}\"")),
                "{QUEUE_FILE} no longer uses {value}; update queue_values()"
            );
        }
    }
    assert!(checked > 200, "only {checked} statements were found");
    assert!(unexpected.is_empty(), "{}", unexpected.join("\n"));
    let fixed = known.iter().filter(|entry| !entry.2).collect::<Vec<_>>();
    assert!(
        fixed.is_empty(),
        "these no longer fail; remove them from schema_contract_known_failures.txt: {fixed:?}"
    );
}

#[test]
fn dat_004_no_service_contains_ddl() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut offenders = Vec::new();
    for package in std::fs::read_dir(&crates).unwrap() {
        let source = package.unwrap().path().join("src");
        if !source.is_dir() {
            continue;
        }
        for path in rust_files(&source) {
            let name = path
                .strip_prefix(&crates)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let text = std::fs::read_to_string(&path)
                .unwrap()
                .replace("\r\n", "\n");
            for literal in string_literals(&text) {
                if is_ddl(&literal.text) {
                    offenders.push((name.clone(), literal.text));
                }
            }
        }
    }
    // The command `universus` is no service. Going back to a dump without containers, it
    // empties the database as its owner and lets pg_restore make the tables again. That
    // is one statement in one text; any other is an offence there too.
    let (emptying, offenders): (Vec<_>, Vec<_>) =
        offenders.into_iter().partition(|(name, text)| {
            name == "universus-cli/src/installed.rs"
                && text.contains("EXECUTE 'DROP TABLE ' || next_one || ' CASCADE';")
                && !is_ddl(&text.replacen("DROP TABLE", "", 1))
        });
    assert!(
        offenders.is_empty(),
        "DDL outside the migrations: {offenders:?}"
    );
    assert_eq!(emptying.len(), 1, "the exception is not needed any more");
    // So nothing of it can be in a service.
    for package in std::fs::read_dir(&crates).unwrap() {
        let manifest = package.unwrap().path().join("Cargo.toml");
        if let Ok(text) = std::fs::read_to_string(&manifest) {
            assert!(
                !text
                    .lines()
                    .any(|line| line.trim_start().starts_with("universus-cli")),
                "{} uses the command",
                manifest.display()
            );
        }
    }
}

/// Everything about the schema that a service can notice.
async fn fingerprint(client: &Client) -> BTreeSet<String> {
    client
        .query(
            "SELECT 'column ' || table_name || '.' || column_name || ' '
                    || udt_name || COALESCE('(' || character_maximum_length || ')', '')
                    || ' null=' || is_nullable || ' identity=' || is_identity
                    || ' default=' || COALESCE(column_default, '-')
             FROM information_schema.columns WHERE table_schema = 'public'
             UNION ALL
             SELECT 'constraint ' || conrelid::REGCLASS || ' ' || conname || ' '
                    || pg_get_constraintdef(oid)
             FROM pg_constraint WHERE connamespace = 'public'::REGNAMESPACE
             UNION ALL
             SELECT 'index ' || indexdef FROM pg_indexes WHERE schemaname = 'public'
             UNION ALL
             SELECT 'trigger ' || tgrelid::REGCLASS || ' ' || pg_get_triggerdef(oid)
             FROM pg_trigger WHERE NOT tgisinternal
             UNION ALL
             SELECT 'function ' || oid::REGPROCEDURE || ' ' || md5(prosrc)
             FROM pg_proc WHERE pronamespace = 'public'::REGNAMESPACE",
            &[],
        )
        .await
        .expect("schema fingerprint")
        .iter()
        .map(|row| row.get(0))
        .collect()
}

#[tokio::test]
async fn dat_006_a_database_altered_by_old_binaries_ends_with_the_fresh_schema() {
    let fresh = fingerprint(&TestDatabase::create().await.client().await).await;
    // 47 was the last step when services began to create tables, 102 the last
    // one before they stopped.
    for altered_at in [47, 102] {
        let db = TestDatabase::create_empty().await;
        db.migrate_through(altered_at).await;
        let client = db.client().await;
        client
            .batch_execute(RUNTIME_SCHEMA)
            .await
            .expect("old runtime schema");
        client
            .batch_execute(
                "INSERT INTO scheduled_tasks (task_type, payload, run_at, task_key)
                    VALUES ('kept', '{}', now(), 'kept');
                 INSERT INTO cross_server_messages
                    (source_server_id, target_server_id, message_type, payload)
                    VALUES ('a', 'b', 'kept', '{}');
                 UPDATE shard_routing_meta SET migration_count = 7;
                 INSERT INTO users (username, email, password_hash)
                    VALUES ('old_player', 'old_player@example.test', 'hash');
                 INSERT INTO analytics_events (event_type, user_id, properties)
                    SELECT 'kept', id, '{\"kept\": true}' FROM users
                    WHERE username = 'old_player';
                 -- An erased row: erasure knew only event_properties.
                 INSERT INTO analytics_events
                    (event_type, user_id, event_properties, properties)
                    VALUES ('erased', NULL, '{}', '{\"email\": \"gone@example.test\"}');",
            )
            .await
            .expect("rows written by old services");
        if altered_at == 47 {
            // The table an old service made had no check on the speed.
            client
                .batch_execute("INSERT INTO universes (name, speed) VALUES ('Stopped', 0)")
                .await
                .expect("universe of an old service");
        }
        db.migrate().await;

        let upgraded = fingerprint(&client).await;
        let difference = fresh.symmetric_difference(&upgraded).collect::<Vec<_>>();
        assert!(
            difference.is_empty(),
            "altered at {altered_at}: {difference:#?}"
        );
        let kept = client
            .query_one(
                "SELECT (SELECT COUNT(*) FROM scheduled_tasks WHERE task_key = 'kept')
                      + (SELECT COUNT(*) FROM cross_server_messages WHERE message_type = 'kept')
                      + (SELECT COUNT(*) FROM analytics_events
                         WHERE event_properties = '{\"kept\": true}')
                      + (SELECT migration_count FROM shard_routing_meta)",
                &[],
            )
            .await
            .unwrap()
            .get::<_, i64>(0);
        assert_eq!(kept, 10, "altered at {altered_at}: rows were lost");
        let erased = client
            .query_one(
                "SELECT to_jsonb(event)::TEXT FROM analytics_events AS event
                 WHERE event_type = 'erased'",
                &[],
            )
            .await
            .unwrap()
            .get::<_, String>(0);
        assert!(
            !erased.contains("gone@example.test"),
            "altered at {altered_at}: migrating restored erased data: {erased}"
        );
    }
}

async fn register(database: &Database, name: &str) -> i32 {
    database
        .register_account_with_starting_state(AccountCreateInput {
            username: name.to_string(),
            email: format!("{name}@example.test"),
            password_hash: "!test!".to_string(),
        })
        .await
        .expect("register")
        .id
        .parse()
        .unwrap()
}

fn shard_server(endpoint: &str, load: i64, health: f64) -> ShardServerUpsert {
    ShardServerUpsert {
        server_id: "shard-1".to_string(),
        server_type: "game".to_string(),
        region: "eu".to_string(),
        endpoint: endpoint.to_string(),
        status: "online".to_string(),
        current_load: load,
        max_capacity: 1_000,
        health_score: health,
    }
}

/// Uses every repository that used to create its own tables, as a role that
/// cannot create anything.
#[tokio::test]
async fn dat_004_a_role_without_create_rights_can_run_the_repositories() {
    let db = TestDatabase::create().await;
    let admin = db.client().await;
    let role = format!("service_{}", db.name());
    let role = &role[..role.len().min(63)];
    admin
        .batch_execute(&format!(
            "CREATE ROLE {role} LOGIN PASSWORD 'service';
             REVOKE CREATE ON SCHEMA public FROM PUBLIC;
             GRANT USAGE ON SCHEMA public TO {role};
             GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO {role};
             GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO {role};"
        ))
        .await
        .expect("service role");
    let owner_url = db.connection_url();
    let (_, address) = owner_url
        .rsplit_once('@')
        .expect("credentials in the test URL");
    let service_url = format!("postgres://{role}:service@{address}");
    let database = Database::from_database_url(&service_url).expect("service pool");
    // For functions that take the caller's transaction.
    let (mut service, connection) = tokio_postgres::connect(&service_url, tokio_postgres::NoTls)
        .await
        .expect("service connection");
    tokio::spawn(connection);
    assert_eq!(
        service
            .query_one("SELECT current_user::TEXT", &[])
            .await
            .unwrap()
            .get::<_, String>(0),
        role
    );
    let may_create = admin
        .query_one(
            "SELECT has_schema_privilege($1, 'public', 'CREATE')",
            &[&role],
        )
        .await
        .unwrap()
        .get::<_, bool>(0);
    assert!(!may_create);

    let player = register(&database, "ServicePlayer").await;
    let moderator = register(&database, "ServiceModerator").await;

    database
        .enqueue_scheduled_task(ScheduledTaskCreateInput {
            task_type: "contract".to_string(),
            payload: serde_json::json!({}),
            run_at_unix: 0,
            task_key: None,
        })
        .await
        .expect("scheduled task");
    assert_eq!(
        database
            .claim_due_scheduled_tasks("worker", 5, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    database
        .enqueue_cross_server_message(CrossServerMessageCreateInput {
            source_server_id: "a".to_string(),
            target_server_id: "b".to_string(),
            message_type: "contract".to_string(),
            payload: serde_json::json!({}),
        })
        .await
        .expect("cross-server message");
    assert_eq!(
        database
            .cross_server_message_stats(Some("b"))
            .await
            .unwrap()
            .queued,
        1
    );

    // DB-5: register, heartbeat, statistics and expiry.
    let first = database
        .upsert_shard_server(shard_server("https://shard-1.example/api", 100, 0.95))
        .await
        .expect("register shard server");
    assert_eq!(first.endpoint, "https://shard-1.example/api");
    assert_eq!((first.current_load, first.max_capacity), (100, 1_000));
    assert!((first.health_score - 0.95).abs() < 1e-9);
    database
        .upsert_shard_server(shard_server("http://10.0.0.4:4000", 850, 0.5))
        .await
        .expect("heartbeat");
    let health = database
        .shard_health("shard-1")
        .await
        .unwrap()
        .expect("known server");
    assert!((health.load_percent - 85.0).abs() < 1e-9);
    assert!(health.last_heartbeat_unix > 1_700_000_000);
    let stats = database.shard_routing_stats().await.unwrap();
    assert_eq!(
        (
            stats.total_servers,
            stats.healthy_servers,
            stats.overloaded_servers
        ),
        (1, 0, 1)
    );
    assert_eq!(stats.migration_count, 0, "a heartbeat is not a migration");
    let address = admin
        .query_one("SELECT host_address, port FROM shard_servers", &[])
        .await
        .unwrap();
    assert_eq!(
        (address.get::<_, &str>(0), address.get::<_, i32>(1)),
        ("10.0.0.4", 4_000)
    );
    assert_eq!(database.expire_stale_shard_servers(60).await.unwrap(), 0);
    admin
        .execute(
            "UPDATE shard_servers SET last_heartbeat = now() - INTERVAL '2 minutes'",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(database.expire_stale_shard_servers(60).await.unwrap(), 1);
    assert_eq!(
        database.list_shard_servers().await.unwrap()[0].status,
        "offline"
    );

    // DB-4: chat restrictions with and without a channel.
    let transaction = service.transaction().await.unwrap();
    for reason in ["first", "second"] {
        set_chat_mute(&transaction, player, None, reason, Some(moderator), None)
            .await
            .expect("mute");
    }
    let listed = active_chat_mutes(&transaction, player).await.unwrap();
    assert_eq!(listed.len(), 1, "the second mute replaces the first");
    assert_eq!(
        (listed[0].reason.as_str(), listed[0].expires_at_unix),
        ("second", None)
    );
    assert!(lift_chat_mute(&transaction, player, None)
        .await
        .unwrap()
        .is_some());
    transaction.commit().await.unwrap();

    // Chat, and the hints that triggers write with the rights of this role.
    admin
        .execute("UPDATE users SET email_verified = TRUE", &[])
        .await
        .unwrap();
    let cursor = database.live_cursor().await.expect("live cursor");
    let channel = database.chat_channels(player).await.expect("channels")[0].id;
    let line = database
        .send_chat_line(player, channel, "contract", "a line")
        .await
        .expect("send a line")
        .line;
    let history = database
        .chat_history(moderator, channel, ChatPage::Latest, None)
        .await
        .expect("chat history");
    assert_eq!(history.lines, std::slice::from_ref(&line));
    let case = database
        .report_chat_line(
            moderator,
            line.id,
            game_messaging::ReportReason::Insult,
            None,
        )
        .await
        .expect("report a line");
    let transaction = service.transaction().await.unwrap();
    set_chat_mute(&transaction, player, None, "third", Some(moderator), None)
        .await
        .expect("mute");
    assert!(open_reported_chat_line(&transaction, case, moderator)
        .await
        .expect("open a reported line")
        .is_some());
    assert!(delete_chat_line(&transaction, line.id)
        .await
        .expect("delete a line")
        .is_some());
    let search = ChatLogSearch {
        limit: 10,
        ..ChatLogSearch::default()
    };
    assert_eq!(
        search_chat_log(&transaction, 1, &search)
            .await
            .expect("chat log")
            .len(),
        1
    );
    // The triggers of the other tables use the same function or the same insert.
    transaction
        .batch_execute(&format!(
            "INSERT INTO messages (from_user_id, to_user_id, subject, content, message_type)
             VALUES ({moderator}, {player}, 'a', 'b', 'player_message');
             UPDATE users SET auth_epoch = auth_epoch + 1 WHERE id = {player};"
        ))
        .await
        .expect("changes with triggers");
    transaction.commit().await.unwrap();
    let (events, cursor) = database
        .read_live_events(&cursor)
        .await
        .expect("read live events");
    let kinds = events
        .iter()
        .map(|event| event.event_type.as_str())
        .collect::<Vec<_>>();
    for kind in [
        "chat.deleted",
        "chat.mute_changed",
        "message.received",
        "session.check",
    ] {
        assert!(kinds.contains(&kind), "{kind} in {kinds:?}");
    }
    assert!(database
        .read_live_events(&cursor)
        .await
        .unwrap()
        .0
        .is_empty());
    database.purge_live_events().await.expect("first horizon");
    service
        .execute(
            "UPDATE live_event_horizons SET taken_at = taken_at - interval '11 minutes'",
            &[],
        )
        .await
        .unwrap();
    assert!(database.purge_live_events().await.expect("purge") > 0);
    let transaction = service.transaction().await.unwrap();
    lift_chat_mute(&transaction, player, None).await.unwrap();
    transaction.commit().await.unwrap();

    // DB-4: moons.
    admin
        .execute(
            "INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields,
                                jump_gate, destroyed_at)
             SELECT planet.id, planet.user_id, planet.universe_id, moon.name, 8000, 1,
                    moon.gate, moon.destroyed_at
             FROM planets AS planet
             CROSS JOIN (VALUES ('Luna', 1, NULL::TIMESTAMPTZ), ('Gone', 0, now()))
                AS moon (name, gate, destroyed_at)
             WHERE planet.user_id = $1",
            &[&player],
        )
        .await
        .unwrap();
    let viewer = player.to_string();
    let moons = database.moons_for_user(&viewer).await.expect("moons");
    assert_eq!(moons.len(), 1, "a destroyed moon is not listed");
    assert_eq!(moons[0].buildings["jump_gate"], 1);
    assert_eq!(moons[0].jump_ready_in_seconds, Some(0));
    assert_eq!(moons[0].name, "Luna");
    assert_eq!(
        database
            .moon_of_planet_for_user(&viewer, moons[0].planet_id)
            .await
            .unwrap()
            .unwrap()
            .id,
        moons[0].id
    );
    assert!(database
        .moon_for_user(&viewer, moons[0].id + 1)
        .await
        .unwrap()
        .is_none());
    assert!(database
        .moon_for_user(&(player + 1).to_string(), moons[0].id)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        database
            .public_moon(&viewer, moons[0].id)
            .await
            .unwrap()
            .unwrap()
            .name,
        "Luna"
    );
    let place = (moons[0].galaxy, moons[0].system, moons[0].position);
    let odds = database
        .moon_destruction_odds(&viewer, place, 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(odds.diameter, 8_000);
    assert!((odds.destroy_chance_percent - 10.557).abs() < 0.001);
    assert_eq!(
        database.phalanx_scans(&viewer, moons[0].id).await,
        Ok(Some(Vec::new()))
    );
    assert!(database
        .moon_order_context(&viewer, &moons[0].id.to_string())
        .await
        .unwrap()
        .is_some());
    // Generated statements name these columns.
    let columns = Building::ALL
        .iter()
        .filter_map(|building| building.column(game_economy::tech::Location::Moon))
        .chain(
            Unit::ALL
                .iter()
                .filter(|unit| unit.class() != UnitClass::Missile)
                .map(|unit| unit.key()),
        )
        .collect::<Vec<_>>()
        .join(", ");
    admin
        .prepare(&format!("SELECT {columns} FROM moons"))
        .await
        .expect("every building and unit of a moon has a column");

    assert!(database.list_acs_groups().await.unwrap().is_empty());
    let universe = database.list_universes().await.unwrap()[0].id;
    let stats = database
        .universe_stats(universe)
        .await
        .expect("universe counts");
    assert_eq!(
        (
            stats.active_players,
            stats.occupied_planets,
            stats.active_wars
        ),
        (0, 2, 0)
    );
    database
        .update_account_last_login(&player.to_string())
        .await
        .unwrap();
    assert_eq!(
        database
            .universe_stats(universe)
            .await
            .unwrap()
            .active_players,
        1
    );

    database
        .set_setting("resources.starting_metal", "900", player, None)
        .await
        .expect("change a setting");
    assert_eq!(
        database
            .balance_settings()
            .await
            .unwrap()
            .economy
            .starting_metal,
        900
    );

    // Roles belong to the server, so the disposable database does not take
    // this one with it.
    admin
        .batch_execute(&format!("DROP OWNED BY {role}; DROP ROLE {role};"))
        .await
        .expect("drop the service role");
}

/// DB-6: every write to `alliance_members` failed in its trigger.
#[tokio::test]
async fn alliance_members_can_be_written_and_keep_the_totals() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let client = db.client().await;
    let founder = register(&database, "AllianceFounder").await;
    let member = register(&database, "AllianceMember").await;
    client
        .batch_execute(&format!(
            "UPDATE player_scores SET total_score = 100 WHERE user_id = {founder};
             UPDATE player_scores SET total_score = 11 WHERE user_id = {member};
             INSERT INTO alliances (id, name, tag, founder_id)
                VALUES (1, 'First', 'ONE', {founder}), (2, 'Second', 'TWO', {member});"
        ))
        .await
        .unwrap();
    let totals = |alliance: i32| {
        let client = &client;
        async move {
            let row = client
                .query_one(
                    "SELECT total_members, total_score, total_planets FROM alliances WHERE id = $1",
                    &[&alliance],
                )
                .await
                .unwrap();
            (
                row.get::<_, i32>(0),
                row.get::<_, i64>(1),
                row.get::<_, i32>(2),
            )
        }
    };
    client
        .batch_execute(&format!(
            "INSERT INTO alliance_members (alliance_id, user_id, rank)
             VALUES (1, {founder}, 'founder'), (1, {member}, 'recruit')"
        ))
        .await
        .expect("insert members");
    assert_eq!(totals(1).await, (2, 111, 2));
    client
        .batch_execute(&format!(
            "UPDATE alliance_members SET rank = 'officer' WHERE user_id = {member};
             UPDATE alliance_members SET alliance_id = 2 WHERE user_id = {member};"
        ))
        .await
        .expect("promote and move a member");
    assert_eq!(totals(1).await, (1, 100, 1));
    assert_eq!(totals(2).await, (1, 11, 1));
    client
        .batch_execute(&format!(
            "DELETE FROM alliance_members WHERE user_id = {member}"
        ))
        .await
        .expect("leave");
    assert_eq!(totals(2).await, (0, 0, 0));
    let events = client
        .query("SELECT event_type FROM alliance_history ORDER BY id", &[])
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<_, String>(0))
        .collect::<Vec<_>>();
    assert_eq!(
        events,
        [
            "member_joined",
            "member_joined",
            "rank_changed",
            "member_left"
        ]
    );
    client
        .batch_execute("DELETE FROM alliances WHERE id = 1")
        .await
        .expect("an alliance with members can be deleted");
}
