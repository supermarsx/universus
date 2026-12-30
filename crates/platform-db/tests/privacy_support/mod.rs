//! Puts a row about a person into every table of the inventory, whatever the
//! tables are, so that no test of export, erasure or retention needs a list of
//! its own.
#![allow(dead_code)]

use platform_db::{
    AuthSessionCreateInput, CommunicationEvidenceKey, DataTable, Database, PrivacyAdminDecision,
    PrivacyAdminDecisionInput, PrivacyRequestCreateInput, PrivacyRequestType, StaffActor,
    DATA_INVENTORY,
};
use tokio_postgres::Client;

/// In every text about the person: name, address, e-mail and telephone.
pub const MARK: &str = "Quillfeather 17 Canary Lane canary@quill.example +15550109999";
/// The parts that a search looks for.
pub const NEEDLES: [&str; 4] = [
    "Quillfeather",
    "Canary Lane",
    "quill.example",
    "15550109999",
];
/// The same parts for somebody else.
pub const OTHER_NEEDLES: [&str; 4] = ["Ravenscroft", "Heron Row", "raven.example", "15550208888"];

/// The marks of a person exchanged for those of somebody else.
fn exchanged(sql: String) -> String {
    let mut sql = sql.replace("quillfeather", "ravenscroft");
    for (mine, others) in NEEDLES.iter().zip(OTHER_NEEDLES) {
        sql = sql.replace(mine, others);
    }
    sql
}

struct Column {
    name: String,
    kind: String,
    required: bool,
    /// Longest text, if there is a limit.
    longest: Option<usize>,
    checks: Vec<String>,
    /// Table and column that it refers to, except accounts and universes.
    parent: Option<(String, String)>,
}

/// Values that a rule of the table asks for and that no rule here can guess.
fn special(table: &str, column: &str) -> Option<&'static str> {
    SPECIAL
        .iter()
        .find(|(known, name, _)| *known == table && *name == column)
        .map(|(_, _, value)| *value)
}

const SPECIAL: &[(&str, &str, &str)] = &[
    ("auth_passkeys", "credential_id", "'Quillfeather-{n}'"),
    ("auth_passkeys", "name", "'Quillfeather Phone'"),
    (
        "auth_passkey_challenges",
        "challenge_id",
        "'Quillfeather-{n}'",
    ),
    ("payment_gifts", "code_hash", "NULL"),
    ("shard_moves", "source_shard_id", "'moved-from'"),
    ("shard_moves", "target_shard_id", "'moved-to'"),
    ("shard_moves", "phase", "'done'"),
    ("shard_moves", "finished_at", "now()"),
    ("shard_moves", "requested_by", "{n}"),
    ("shard_migration_runs", "state", "'done'"),
    ("shard_migration_runs", "finished_at", "now()"),
    ("shard_migration_runs", "requested_by", "{n}"),
    (
        "privacy_retention_settings",
        "evidence_retention_months",
        "6",
    ),
    ("privacy_retention_runs", "actor_type", "'system'"),
    ("ladders", "rewards", "'[]'"),
    ("ladders", "start_time", "now()"),
    ("ladders", "end_time", "now() + INTERVAL '1 second'"),
    ("config_change_history", "changed_by", "{n}"),
    ("mcp_policy_versions", "created_by", "{n}"),
    ("score_checks", "finished_at", "now()"),
    ("status_incidents", "end_time", "now()"),
    ("scheduled_tasks", "status", "'done'"),
    ("user_blocks", "is_active", "FALSE"),
    ("shop_premium_subscriptions", "ended_at", "now()"),
    ("shop_discount_uses", "state", "'used'"),
    ("research_queue", "status", "'completed'"),
    ("player_events", "processed_at", "now()"),
    ("payment_refunds", "state", "'sent'"),
    ("payment_orders", "status", "'paid'"),
    ("payment_orders", "can_be_paid", "FALSE"),
    ("missile_attacks", "outcome", "'hit'"),
    ("missile_attacks", "destroyed", "'{}'"),
    ("missile_attacks", "intercepted", "0"),
    ("missile_attacks", "resolved_at", "now()"),
    ("missile_attacks", "status", "'resolved'"),
    ("market_listings", "ended_at", "now()"),
    ("market_listings", "accepted_at", "now()"),
    ("market_listings", "status", "'completed'"),
    (
        "gdpr_requests",
        "retention_until",
        "now() + INTERVAL '6 months'",
    ),
    ("gdpr_requests", "completed_at", "now()"),
    ("gdpr_requests", "status", "'completed'"),
    ("gameplay_modifiers", "ends_at", "now()"),
    ("fleets", "terminal_at", "now()"),
    ("diplomatic_relations", "terminated_at", "now()"),
    ("diplomatic_proposals", "status", "'rejected'"),
    ("communication_outbox", "terminal_at", "now()"),
    ("communication_outbox", "sent_at", "now()"),
    ("communication_outbox", "state", "'sent'"),
    ("chat_restrictions", "expires_at", "now()"),
    ("alliance_treasury_deliveries", "ended_at", "now()"),
    ("alliance_treasury_deliveries", "status", "'done'"),
    ("alliance_applications", "status", "'accepted'"),
    ("acs_groups", "status", "'completed'"),
    ("account_suspensions", "lifted_at", "now()"),
    ("account_suspensions", "is_active", "FALSE"),
    // A trigger never lets an account number in.
    ("analytics_events", "user_id", "NULL"),
    ("moderation_cases", "status", "'closed'"),
    ("moderation_cases", "closed_at", "now()"),
    (
        "mcp_connections",
        "client_id",
        "'client-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'",
    ),
    ("mcp_connections", "code_challenge", "repeat('a', 43)"),
    ("alliance_wars", "status", "'ended'"),
    ("alliance_wars", "ended_at", "now()"),
    ("alliance_wars", "ends_at", "now()"),
    ("alliance_wars", "defender_alliance_id", "{n}"),
    ("diplomatic_relations", "target_alliance_id", "{n}"),
    ("diplomatic_proposals", "to_alliance_id", "{n}"),
    ("premium_gifts", "purchase_id", "{n}"),
    ("shipyard_queue", "status", "'completed'"),
    ("construction_queue", "status", "'completed'"),
    (
        "auth_refresh_tokens",
        "expires_at",
        "now() + INTERVAL '1 hour'",
    ),
    (
        "analytics_events",
        "pseudonym",
        "analytics_pseudonym({person})",
    ),
    ("auth_sessions", "session_id", "lpad('{n}', 64, '0')"),
    ("auth_sessions", "family_id", "lpad('{n}', 64, '0')"),
    ("auth_sessions", "expires_at", "now() + INTERVAL '1 hour'"),
    ("auth_sessions", "season_owner_epoch", "0"),
    ("auth_sessions", "staff_site", "false"),
    (
        "theme_preferences",
        "sidebar_items",
        r#"'{"hidden":["/reports"],"order":["/fleet"]}'"#,
    ),
    ("auth_oauth_flows", "issuer", "'https://issuer.example'"),
    ("user_sessions", "latitude", "12"),
    ("user_sessions", "longitude", "12"),
    ("privacy_execution_events", "actor_type", "'worker'"),
    ("antiabuse_findings", "verdict", "'confirmed'"),
    ("antiabuse_findings", "judged_at", "now()"),
    ("household_declarations", "declared_name", "'quillfeather'"),
    ("shop_gifts", "gift_code", "'gift-{n}'"),
    // Approved: such a row has a text in every column that can hold one.
    ("staff_grants", "status", "'approved'"),
    ("staff_grants", "decided_by", "{n} + 1"),
    ("staff_grants", "decided_at", "now()"),
    ("staff_audit_log", "result", "'refused'"),
    ("staff_audit_log", "refusal", "'filler'"),
    ("staff_audit_log", "target_type", "'player'"),
    ("auth_sessions", "client_network", "'quill.example'"),
    ("auth_action_tokens", "event_id", "lpad('{n}', 64, '0')"),
    (
        "auth_action_tokens",
        "expires_at",
        "now() + INTERVAL '1 hour'",
    ),
    ("auth_external_identities", "provider", "'google'"),
    ("account_terms_acceptances", "minimum_age", "13"),
    ("auth_oauth_flows", "intent", "'link'"),
    ("auth_oauth_flows", "session_id", "'session-{n}'"),
    ("auth_oauth_flows", "home_universe", "1"),
    (
        "communication_phone_verifications",
        "event_id",
        "lpad('{n}', 64, '0')",
    ),
    (
        "communication_phone_verifications",
        "phone_number",
        "'+15550109999'",
    ),
    (
        "communication_control_events",
        "control_type",
        "'verified_contact'",
    ),
    ("communication_control_events", "action", "'verified'"),
    ("communication_control_events", "category", "NULL"),
    ("support_cases", "category", "'other'"),
    ("support_cases", "subject", "'other'"),
    ("funding_payments", "kind", "'donation'"),
    ("funding_payments", "mode", "'test'"),
    ("funding_payments", "currency", "'EUR'"),
    ("funding_payments", "cents", "500"),
    ("funding_payments", "closed", "TRUE"),
    (
        "communication_outbox",
        "payload_identity",
        "'transaction:{n}'",
    ),
    (
        "communication_verified_contacts",
        "expires_at",
        "now() + INTERVAL '1 day'",
    ),
    ("privacy_export_artifacts", "encryption_key_id", "'key'"),
    (
        "privacy_export_artifacts",
        "encryption_nonce",
        "decode(repeat('ab', 12), 'hex')",
    ),
    (
        "privacy_export_artifacts",
        "plaintext_sha256",
        "decode(repeat('ab', 32), 'hex')",
    ),
    ("privacy_execution_events", "field_names", "'{email}'"),
    ("privacy_execution_events", "subject_hmac", "NULL"),
    (
        "privacy_correction_executions",
        "applied_fields",
        "'{email}'",
    ),
    ("gdpr_requests", "payload_key_id", "'key'"),
    (
        "gdpr_requests",
        "payload_nonce",
        "decode(repeat('ab', 12), 'hex')",
    ),
    (
        "gdpr_requests",
        "payload_sha256",
        "decode(repeat('ab', 32), 'hex')",
    ),
    ("privacy_legal_holds", "released_at", "now()"),
    ("espionage_reports", "counter_espionage_chance", "0"),
    ("missile_attacks", "arrives_at", "now() + INTERVAL '1 hour'"),
    ("alliance_depot_supplies", "hold_seconds", "60"),
    ("market_listings", "wanted_resource", "'crystal'"),
    ("market_listings", "expires_at", "now() + INTERVAL '1 day'"),
    ("fleets", "status", "'legacy_unclassified'"),
    ("gameplay_modifiers", "bonus_percent", "10"),
    ("diplomatic_proposals", "from_alliance_id", "1"),
    ("analytics_page_counts", "day", "CURRENT_DATE - ({n} % 997)"),
    ("season_passes", "price", "5"),
    ("universe_invitations", "max_uses", "10"),
    (
        "event_rule_periods",
        "rule_overrides",
        r#"'{"resources.production_multiplier":"2"}'"#,
    ),
    ("event_rule_periods", "ends_at", "now() + interval '1 day'"),
    (
        "scheduled_rate_periods",
        "rule_overrides",
        r#"'{"resources.production_multiplier":2}'"#,
    ),
    ("scheduled_rate_periods", "starts_at", "now()"),
    (
        "scheduled_rate_periods",
        "ends_at",
        "now() + interval '1 day'",
    ),
    ("timed_player_events", "starts_at", "now()"),
    ("timed_player_events", "ends_at", "now() + interval '1 day'"),
    ("timed_player_events", "reward_dm", "5"),
    ("player_events", "stat", "'logins'"),
    ("antiabuse_findings", "severity", "1"),
    ("ban_appeals", "status", "'rejected'"),
    ("ban_appeals", "decided_at", "now()"),
    ("shop_discount_uses", "code_id", "{n}"),
    ("payment_orders", "currency", "'EUR'"),
    ("payment_orders", "credited", "0"),
    ("dark_matter_ledger", "kind", "'purchase'"),
    ("premium_effects", "ends_at", "now() + INTERVAL '1 day'"),
    ("matrix_claims", "level", "1"),
    ("mcp_change_receipts", "done", "TRUE"),
    ("mcp_tokens", "expires_at", "now() + INTERVAL '1 day'"),
    ("mcp_tokens", "scopes", "'{read}'"),
    ("mcp_tokens", "name", "'Quillfeather {n}'"),
    ("staff_audit_log", "action", "'filler.action'"),
    ("staff_audit_log", "client_address", "'quill.example'"),
    ("staff_refusal_counts", "client_address", "'quill.example'"),
    ("staff_views", "ends_at", "now() + INTERVAL '10 minutes'"),
    ("staff_views", "view_id", "'view.' || lpad('{n}', 24, '0')"),
    ("planets", "galaxy", "1 + {n} % 9"),
    ("planets", "system", "1 + {n} % 499"),
    ("planets", "position", "1 + {n} % 15"),
    ("planet_resources", "planet_id", "{n}"),
];

fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// The first value of a list like `col = ANY (ARRAY['a'::text, 'b'::text])`.
fn listed(column: &str, checks: &[String]) -> Option<String> {
    checks.iter().find_map(|check| {
        let at = [
            format!("({column} = ANY"),
            format!("({column})::text = ANY"),
            format!("({column} = '"),
            format!("(({column})::text = '"),
        ]
        .iter()
        .find_map(|form| check.find(form.as_str()))?;
        let rest = &check[at..];
        let start = rest.find('\'')? + 1;
        let end = rest[start..].find('\'')? + start;
        Some(rest[start..end].to_string())
    })
}

fn bytes_wanted(column: &str, checks: &[String]) -> usize {
    checks
        .iter()
        .find_map(|check| {
            let form = format!("octet_length({column}) = ");
            let at = check.find(&form)? + form.len();
            check[at..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .ok()
        })
        .unwrap_or(32)
}

fn value(table: &DataTable, column: &Column, number: i64, universe: i64) -> String {
    let personal = table.personal.contains(&column.name.as_str());
    if let Some(value) = special(table.name, &column.name) {
        return value.replace("{n}", &number.to_string());
    }
    match (table.name, column.name.as_str()) {
        ("staff_chat_channels" | "staff_chat_lines", "scope_id") => return universe.to_string(),
        ("staff_chat_channels", "id") => return format!("{universe} * 100 + 1 + {number} % 31"),
        ("staff_chat_lines", "channel_id") => return format!("{universe} * 100"),
        _ => {}
    }
    if column.name == "universe_id" {
        return literal(&universe.to_string());
    }
    if let Some((parent, key)) = &column.parent {
        // The row written last is one of the same person.
        return format!(
            "COALESCE((SELECT {key} FROM {parent} ORDER BY ctid DESC LIMIT 1), {})",
            match column.kind.as_str() {
                "int2" | "int4" | "int8" => number.to_string(),
                _ => literal(&format!("filler-{number}")),
            }
        );
    }
    match column.kind.as_str() {
        "int2" => "1".to_string(),
        "int4" | "int8" | "numeric" | "float4" | "float8" => number.to_string(),
        "bool" => "FALSE".to_string(),
        "timestamptz" | "timestamp" => "now()".to_string(),
        "date" => "CURRENT_DATE".to_string(),
        "interval" => "INTERVAL '1 day'".to_string(),
        "uuid" => "gen_random_uuid()".to_string(),
        "inet" => "'203.0.113.77'".to_string(),
        "jsonb" if table.name == "chat_messages" && column.name == "edit_history" => {
            literal(&format!("[{{\"text\": \"{MARK}\"}}]"))
        }
        "json" | "jsonb" if personal => literal(&format!("{{\"note\": \"{MARK}\"}}")),
        "json" | "jsonb" => "'{}'".to_string(),
        "bytea" => format!(
            "decode(lpad(to_hex({number}), {}, '0'), 'hex')",
            bytes_wanted(&column.name, &column.checks) * 2
        ),
        "text" | "varchar" | "bpchar" | "citext" => match listed(&column.name, &column.checks) {
            Some(known) => literal(&known),
            None if personal => literal(&match column.longest.unwrap_or(1_000) {
                80.. => format!("{MARK} {number}"),
                45..=79 => format!("Quillfeather canary@quill.example {number}"),
                21..=44 => format!("quill.example {number}"),
                15..=20 => "quill.example".to_string(),
                12..=14 => "Quillfeather".to_string(),
                _ => "x".to_string(),
            }),
            None => {
                let text = format!("filler-{number}");
                let from = text.len().saturating_sub(column.longest.unwrap_or(100));
                literal(&text[from..])
            }
        },
        array if array.starts_with('_') => {
            if personal && array == "_text" {
                format!("ARRAY[{}]", literal(MARK))
            } else {
                "'{}'".to_string()
            }
        }
        // An enumeration.
        other => format!("(enum_range(NULL::{other}))[1]"),
    }
}

/// A row for each table and each of its columns that name a person, with
/// `person` there and `other` in the other such columns. Returns what could not
/// be written, so that a test names all of it at once.
pub async fn fill(client: &Client, person: i32, other: i32) -> Vec<String> {
    fill_with(client, person, other, 700_000, false).await
}

/// `first` keeps the numbers of several calls apart. With `somebody_else` the
/// texts have the marks of [`OTHER_NEEDLES`].
pub async fn fill_with(
    client: &Client,
    person: i32,
    other: i32,
    first: i64,
    somebody_else: bool,
) -> Vec<String> {
    fill_in(client, 1, person, other, first, somebody_else).await
}

/// [`fill_with`] for people of another universe.
pub async fn fill_in(
    client: &Client,
    universe: i64,
    person: i32,
    other: i32,
    first: i64,
    somebody_else: bool,
) -> Vec<String> {
    let marks = if somebody_else { exchanged } else { |sql| sql };
    let owned = |table: &DataTable| !(table.people.is_empty() && table.held.is_empty());
    fill_tables(client, universe, person, other, first, marks, owned).await
}

/// A row in each of these tables, for a person of another universe.
pub async fn fill_in_universe(
    client: &Client,
    universe: i64,
    person: i32,
    other: i32,
    first: i64,
    tables: &[String],
) -> Vec<String> {
    let chosen = |table: &DataTable| tables.iter().any(|name| name == table.name);
    fill_tables(client, universe, person, other, first, |sql| sql, chosen).await
}

/// A row in every table with an end that belongs to nobody.
pub async fn fill_the_operators(client: &Client) -> Vec<String> {
    let of_the_operator = |table: &DataTable| {
        table.people.is_empty() && table.held.is_empty() && table.retention_rule().is_some()
    };
    client
        .batch_execute(
            "INSERT INTO directory_shards (shard_id, ordinal)
             VALUES ('moved-from', 98), ('moved-to', 99)",
        )
        .await
        .unwrap();
    fill_tables(client, 1, 1, 2, 600_000, |sql| sql, of_the_operator).await
}

async fn fill_tables(
    client: &Client,
    universe: i64,
    person: i32,
    other: i32,
    first: i64,
    marks: fn(String) -> String,
    chosen: impl Fn(&DataTable) -> bool,
) -> Vec<String> {
    let mut faults = Vec::new();
    let mut number = first;
    client
        .batch_execute("SET session_replication_role = replica")
        .await
        .unwrap();
    client
        .batch_execute(
            "INSERT INTO mcp_clients (client_id, name, redirect_uris, expires_at)
             VALUES ('client-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'Program', '{https://program.example}', now() + INTERVAL '1 day')
             ON CONFLICT DO NOTHING",
        )
        .await
        .unwrap();
    // The inventory lists what depends on something else before that.
    for table in DATA_INVENTORY
        .iter()
        .rev()
        .filter(|table| table.name != "users" && chosen(table))
    {
        let columns = columns(client, table.name).await;
        // Without such a column, the row belongs to whom its parent belongs.
        let person_columns = match table.people {
            [] => &["-"],
            columns => columns,
        };
        // The first column is the owner's. Written last, that row is the one
        // which the rows depending on it find.
        for person_column in person_columns.iter().rev() {
            number += 1;
            let mut names = Vec::new();
            let mut values = Vec::new();
            for column in &columns {
                let name = column.name.as_str();
                let written = if let Some(value) =
                    special(table.name, name).filter(|_| table.people.contains(&name))
                {
                    value.to_string()
                } else if table.people.contains(&name) {
                    let who = match name {
                        name if name == *person_column => person,
                        // The lower number is always the first of the two.
                        "user1_id" => person - 1,
                        // A friendship is unique in both directions. Exercise
                        // both ends using two different counterparties.
                        "user_id" if table.name == "player_relationships" => person - 1,
                        _ => other,
                    };
                    match column.kind.as_str() {
                        "text" | "varchar" => literal(&who.to_string()),
                        "_int4" => format!("ARRAY[{who}]"),
                        _ => who.to_string(),
                    }
                } else if column.required
                    // The default is the first universe.
                    || (table.name == "planets" && name == "universe_id")
                    || (table.people.is_empty() && column.parent.is_some())
                    || table.personal.contains(&name)
                    || special(table.name, name).is_some()
                {
                    value(table, column, number, universe)
                } else {
                    continue;
                };
                names.push(format!("\"{name}\""));
                values.push(written);
            }
            let mut sql = format!(
                "INSERT INTO {} ({}) VALUES ({})",
                table.name,
                names.join(", "),
                values.join(", ")
            );
            sql = sql.replace("{person}", &person.to_string());
            sql = marks(sql);
            if let Err(error) = client.batch_execute(&sql).await {
                // A trigger has already written the only row that there can be.
                if *person_column != "-"
                    && error.code() == Some(&tokio_postgres::error::SqlState::UNIQUE_VIOLATION)
                {
                    let there = client
                        .query(
                            &format!(
                                "SELECT 1 FROM {} WHERE {person_column}::TEXT = $1",
                                table.name
                            ),
                            &[&person.to_string()],
                        )
                        .await
                        .unwrap();
                    if !there.is_empty() {
                        continue;
                    }
                }
                let cause = error
                    .as_db_error()
                    .map_or_else(|| error.to_string(), |cause| cause.to_string());
                faults.push(format!("{}.{person_column}: {cause}", table.name));
            }
        }
    }
    client
        .batch_execute("SET session_replication_role = origin")
        .await
        .unwrap();
    faults
}

async fn columns(client: &Client, table: &str) -> Vec<Column> {
    let checks: Vec<String> = client
        .query(
            "SELECT pg_get_constraintdef(oid) FROM pg_constraint
             WHERE conrelid = $1::TEXT::REGCLASS AND contype = 'c'",
            &[&table],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    let parents: Vec<(String, String, String)> = client
        .query(
            "SELECT own.attname::TEXT, parents.relname::TEXT, key.attname::TEXT
             FROM pg_constraint AS keys
             CROSS JOIN LATERAL unnest(conkey, confkey) AS pair (own, parent)
             JOIN pg_class AS parents ON parents.oid = confrelid
             JOIN pg_attribute AS own ON own.attrelid = conrelid AND own.attnum = pair.own
             JOIN pg_attribute AS key ON key.attrelid = confrelid AND key.attnum = pair.parent
             WHERE conrelid = $1::TEXT::REGCLASS AND contype = 'f'
               AND confrelid <> conrelid
               AND parents.relname NOT IN ('users', 'universes') AND own.attname <> 'universe_id'",
            &[&table],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect();
    client
        .query(
            "SELECT attname::TEXT, typname::TEXT, attnotnull AND NOT atthasdef AS required,
                    CASE WHEN typname IN ('varchar', 'bpchar') AND atttypmod > 4
                         THEN atttypmod - 4 END AS longest
             FROM pg_attribute JOIN pg_type ON pg_type.oid = atttypid
             WHERE attrelid = $1::TEXT::REGCLASS AND attnum > 0 AND NOT attisdropped
               AND attidentity = '' AND attgenerated = '' ORDER BY attnum",
            &[&table],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| Column {
            name: row.get(0),
            kind: row.get(1),
            required: row.get(2),
            longest: row.get::<_, Option<i32>>(3).map(|longest| longest as usize),
            checks: checks.clone(),
            parent: parents
                .iter()
                .find(|(own, ..)| *own == row.get::<_, String>(0))
                .map(|(_, parent, key)| (parent.clone(), key.clone())),
        })
        .collect()
}

/// Where words of an erased person may stay, and why. Everything else must be
/// free of them.
pub const STAYS: &[(&str, &str)] = &[
    (
        "messages",
        "sent to others, who keep them from a deleted player",
    ),
    ("alliances", "text of the alliance, not of its founder"),
    ("alliance_announcements", "text of the alliance"),
    ("alliance_history", "text of the alliance"),
    ("diplomatic_proposals", "agreed between two alliances"),
    ("diplomatic_relations", "agreed between two alliances"),
    (
        "premium_purchases",
        "of another player, for a gift; the answer names nobody",
    ),
    (
        "payment_events",
        "facts of a payment, stored without name or address",
    ),
    (
        "staff_audit_log",
        "proof of what staff did; names accounts by number",
    ),
];

/// Every table that holds one of the needles, with the row.
pub async fn search(client: &Client, needles: &[&str]) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let tables = client
        .query(
            "SELECT relname::TEXT FROM pg_class
             WHERE relnamespace = 'public'::REGNAMESPACE AND relkind IN ('r', 'm', 'p') ORDER BY 1",
            &[],
        )
        .await
        .unwrap();
    for table in &tables {
        let table: String = table.get(0);
        let rows = client
            .query(
                &format!(
                    "SELECT to_jsonb(row_of)::TEXT FROM {table} AS row_of
                     WHERE EXISTS (SELECT 1 FROM unnest($1::TEXT[]) AS needle
                                   WHERE position(lower(needle)
                                                  IN lower(to_jsonb(row_of)::TEXT)) > 0)"
                ),
                &[&needles],
            )
            .await
            .unwrap();
        found.extend(rows.iter().map(|row| (table.clone(), row.get(0))));
    }
    found
}

/// Moves every point in time of every listed table back.
pub async fn in_the_past(client: &Client, months: i32) {
    client
        .batch_execute("SET session_replication_role = replica")
        .await
        .unwrap();
    for table in DATA_INVENTORY {
        if matches!(table.name, "users" | "universes")
            || !(table.is_personal() || table.retention_rule().is_some())
        {
            continue;
        }
        let times: Vec<String> = client
            .query(
                "SELECT attname::TEXT FROM pg_attribute JOIN pg_type ON pg_type.oid = atttypid
                 WHERE attrelid = $1::TEXT::REGCLASS AND attnum > 0 AND NOT attisdropped
                   AND attgenerated = '' AND typname IN ('timestamp', 'timestamptz', 'date')",
                &[&table.name],
            )
            .await
            .unwrap()
            .iter()
            .map(|row| row.get(0))
            .collect();
        if times.is_empty() {
            continue;
        }
        let set: Vec<String> = times
            .iter()
            .map(|name| format!("{name} = {name} - make_interval(months => {months})"))
            .collect();
        client
            .batch_execute(&format!("UPDATE {} SET {}", table.name, set.join(", ")))
            .await
            .unwrap_or_else(|error| panic!("{}: {error:?}", table.name));
    }
    client
        .batch_execute("SET session_replication_role = origin")
        .await
        .unwrap();
}

/// The two admins who approve in these tests.
pub const ADMINS: [i32; 2] = [901, 902];

pub async fn erase(database: &Database, client: &Client, person: i32) {
    client
        .execute(
            "DELETE FROM gdpr_requests WHERE user_id = $1 AND request_type = 'erasure'",
            &[&person],
        )
        .await
        .unwrap();
    let request = database
        .create_privacy_request(PrivacyRequestCreateInput {
            universe_id: 1,
            user_id: person,
            request_type: PrivacyRequestType::Erasure,
            idempotency_key: format!("erase-{person}"),
            request_source: "coverage".to_string(),
            requester_ip_digest: None,
            encrypted_payload: None,
            erasure_cooling_off_seconds: Some(0),
        })
        .await
        .unwrap();
    for admin_user_id in ADMINS {
        database
            .record_privacy_admin_decision(PrivacyAdminDecisionInput {
                universe_id: 1,
                request_id: request.id,
                admin_user_id,
                decision: PrivacyAdminDecision::Approve,
                reason_code: "approved".to_string(),
            })
            .await
            .unwrap();
    }
    let job = database
        .claim_privacy_jobs("coverage", None, 100, 60)
        .await
        .unwrap()
        .into_iter()
        .find(|job| job.request_id == request.id)
        .unwrap();
    database
        .complete_privacy_erasure_job(
            job.id,
            "coverage",
            &CommunicationEvidenceKey::new(vec![7; 32]).unwrap(),
        )
        .await
        .unwrap();
}

/// An open office of a member of staff, with step-up done.
pub async fn open_office(
    db: &platform_testkit::TestDatabase,
    database: &Database,
    user_id: i32,
) -> StaffActor {
    let session = platform_auth::generate_secure_id();
    database
        .create_auth_session(AuthSessionCreateInput {
            account_id: user_id.to_string(),
            session_id: session.clone(),
            family_id: platform_auth::generate_secure_id(),
            refresh_token_digest: platform_auth::refresh_token_digest(&session).to_vec(),
            refresh_expiry_seconds: 86_400,
            max_active_sessions: 5,
            device_label: None,
            ip_digest: None,
            user_agent_digest: None,
            account_throttle_digest: vec![1; 32],
        })
        .await
        .unwrap();
    db.open_staff_session(&session).await;
    StaffActor::session(user_id, &session, None)
}
