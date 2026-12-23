//! Every refusal that a player can meet has a code and an English text.
//!
//! The test reads the sources: each text that a route or a rule behind it
//! refuses with must be in the table of `refusals.rs`, and each code must have
//! a text on the site.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use app_api_gateway::refusals;

/// Route files whose refusals players see.
const ROUTES: &[&str] = &[
    "account",
    "achievements",
    "acs",
    "ads",
    "alliance",
    "analytics",
    "appeals",
    "auth",
    "mcp",
    "mcp_oauth",
    "chat",
    "colonies",
    "communications",
    "debris",
    "fleet",
    "galaxy",
    "gameplay",
    "leaderboard",
    "marketplace",
    "messages",
    "missiles",
    "moons",
    "notifications",
    "oauth",
    "payments",
    "planet_images",
    "planets",
    "player_blocks",
    "privacy",
    "reports",
    "research",
    "second_factor",
    "shipyard",
    "shop",
    "shop_enhanced",
    "simulator",
    "staff_view",
    "themes",
    "users",
];

/// The rules behind them: a file, and the folder of the same name.
const RULES: &[&str] = &[
    "app-api-gateway/src/accounts",
    "app-api-gateway/src/auth_guard",
    "app-api-gateway/src/authorization",
    "app-api-gateway/src/challenge",
    "app-api-gateway/src/client_documents",
    "app-api-gateway/src/custom_css",
    "app-api-gateway/src/order_body",
    "app-api-gateway/src/providers",
    "app-api-gateway/src/rate_limit",
    "app-api-gateway/src/response",
    "app-api-gateway/src/shard_route",
    "app-api-gateway/src/terms",
    "platform-db/src/achievements",
    "platform-db/src/acs_groups",
    "platform-db/src/alliance",
    "platform-db/src/blocks",
    "platform-db/src/chat",
    "platform-db/src/cosmetics",
    "platform-db/src/fleet",
    "platform-db/src/gameplay",
    "platform-db/src/marketplace",
    "platform-db/src/messaging",
    "platform-db/src/missiles",
    "platform-db/src/moons",
    "platform-db/src/notifications",
    "platform-db/src/payments",
    "platform-db/src/premium",
    "platform-db/src/promotions",
    "game-alliance/src",
    "game-galaxy/src",
    "game-chat/src",
    "game-marketplace/src",
    "game-messaging/src",
    "game-fleet/src/movement",
    "game-moon/src/mechanics",
];

/// What a text or code is the argument of when it refuses.
const REFUSING: &[&str] = &[
    "bad_request",
    "conflict",
    "forbidden",
    "invalid",
    "not_found",
    "refusal",
    "refuse",
    "refused",
    "unauthorized",
    "BadRequest",
    "Conflict",
    "Forbidden",
    "Invalid",
    "InvalidQuantity",
    "NoRoom",
    "NotFound",
    "NotNow",
    "Refused",
];

/// Refusals no player meets, with the reason.
const NOT_FOR_PLAYERS: &[(&str, &str)] = &[
    (
        "the event has no text",
        "Only the game itself names an event; a route takes written words",
    ),
    (
        "concurrent change: {error}",
        "A fault of the server, answered with 503",
    ),
    (
        "alliance database error: {error}",
        "A fault of the server, answered with 503",
    ),
    (
        "chat database error: {error}",
        "A fault of the server, answered with 503",
    ),
    (
        "marketplace database error: {error}",
        "A fault of the server, answered with 503",
    ),
    (
        "messaging database error: {error}",
        "A fault of the server, answered with 503",
    ),
    (
        "notification database error: {error}",
        "A fault of the server, answered with 503",
    ),
    (
        "preference database error: {error}",
        "A fault of the server, answered with 503",
    ),
    (
        "database unavailable: {error}",
        "A fault of the server, answered with 503",
    ),
    (
        "database error: {error}",
        "A fault of the server, answered with 503",
    ),
    (
        "negative number of destroyed units: {unit}",
        "A fault of the battle, met by the worker alone",
    ),
    (
        "shard_required",
        "Only for staff and services, who name other players and make universes",
    ),
    (
        "shard_unknown",
        "Only for staff who make a universe on a database they name",
    ),
    (
        "fleet event key already exists: {event_key}",
        "A fault of the server, met by the worker alone",
    ),
    (
        "notification for unknown user {id}",
        "The route answers `Player not found`",
    ),
    (
        "title must have 1 to 200 characters",
        "The route puts it behind `invalid notification` or `invalid preference`",
    ),
    (
        "message must have 1 to 4000 characters",
        "The route puts it behind `invalid notification` or `invalid preference`",
    ),
    (
        "priority must be 1 to 5",
        "The route puts it behind `invalid notification` or `invalid preference`",
    ),
    (
        "reference type must have 1 to 30 characters",
        "The route puts it behind `invalid notification` or `invalid preference`",
    ),
    (
        "minimum priority must be 1 to 5",
        "The route puts it behind `invalid notification` or `invalid preference`",
    ),
    (
        "invalid: {what}",
        "For the log; the shop answers with words of its own",
    ),
    (
        "not found",
        "For the log; the shop answers with words of its own",
    ),
    (
        "not found: {what}",
        "For the log; the shop answers with words of its own",
    ),
    (
        "the email address is not verified",
        "For the log; the shop answers with words of its own",
    ),
    ("a checkout is being made", "Said to the payment provider"),
    (
        "both moons must belong to the same player",
        "Answered as a moon that does not exist",
    ),
    (
        "maximum level {level} reached",
        "The route answers with a code and the facts",
    ),
    (
        "no free field ({} of {} used)",
        "The route answers with a code and the facts",
    ),
    (
        "missing prerequisite: ",
        "The route answers with a code and the facts",
    ),
    (
        "signature_invalid",
        "Said to the provider that delivers emails or SMS",
    ),
    (
        "too_many_requests",
        "Said to the provider that delivers emails or SMS",
    ),
    (
        "The report needs a kind and an email",
        "Said to the provider that delivers emails",
    ),
    (
        "days must be 1 to {ANALYTICS_USAGE_MAX_DAYS}",
        "Said to the staff",
    ),
    (
        "not_staff",
        "Said to the staff, with a text on the admin site",
    ),
    (
        "code and universeId are required",
        "Said to the site, not to a person",
    ),
    ("token is required", "Said to the site, not to a person"),
    ("route is required", "Said to the bot service"),
    ("route is not one of the bot API", "Said to the bot service"),
    (
        "privacy request version changed",
        "The route answers with a code of its own",
    ),
    (
        "an active request of this type already exists",
        "The route answers with a code of its own",
    ),
    (
        "no restriction is active",
        "The route answers with a code of its own",
    ),
    (
        "a restriction is already active",
        "The route answers with a code of its own",
    ),
];

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn rust_files(start: &Path, found: &mut Vec<PathBuf>) {
    let file = start.with_extension("rs");
    if file.is_file() {
        found.push(file);
    }
    if start.is_dir() {
        for entry in std::fs::read_dir(start).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rust_files(&path, found);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                found.push(path);
            }
        }
    }
}

/// The string at the start of `code`, without the joints of its lines.
fn literal(code: &str) -> Option<String> {
    let mut characters = code.strip_prefix('"')?.chars();
    let mut text = String::new();
    loop {
        match characters.next()? {
            '"' => return Some(text),
            '\\' => match characters.next()? {
                '\n' => {
                    let rest = characters.as_str().trim_start();
                    characters = rest.chars();
                }
                escaped => text.push(escaped),
            },
            character => text.push(character),
        }
    }
}

/// The text `code` begins with: a string, a format or a constant of the file.
fn argument(code: &str, file: &str) -> Option<String> {
    let mut code = code.trim_start();
    if let Some(rest) = code.strip_prefix("StatusCode::") {
        code = rest.split_once(',')?.1.trim_start();
    }
    code = code.trim_start_matches('&');
    if let Some(rest) = code.strip_prefix("format!(") {
        code = rest.trim_start();
    }
    if code.starts_with('"') {
        return literal(code);
    }
    let name: String = code
        .chars()
        .take_while(|c| c.is_ascii_uppercase() || *c == '_')
        .collect();
    if name.len() < 3 {
        return None;
    }
    let (_, value) = file.split_once(&format!("const {name}: &str ="))?;
    literal(value.trim_start())
}

/// Everything the file refuses with: what it is the argument of, and the text.
fn refusals_of(file: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for (index, _) in file.match_indices('(') {
        let before = &file[..index];
        let word = before
            .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .next()
            .unwrap();
        if REFUSING.contains(&word) {
            if let Some(text) = argument(&file[index + 1..], file) {
                found.push((word.to_string(), text));
            }
        }
    }
    // What a helper such as `gameplay_error(error, "Order not found")` is given.
    for (index, _) in file.match_indices("_error(") {
        let rest = &file[index..];
        let call = &rest[..rest.find([';', '\n']).unwrap_or(rest.len())];
        if let Some((_, last)) = call.rsplit_once(", \"") {
            let text = literal(&format!("\"{last}")).filter(|text| text.ends_with("not found"));
            found.extend(text.map(|text| ("given".into(), text)));
        }
    }
    // What an error says of itself.
    for (index, _) in file.match_indices("Display for ") {
        let name = file[index + 12..].split([' ', '<']).next().unwrap();
        if !(name.ends_with("Error") || name.ends_with("Refusal")) {
            continue;
        }
        let end = file[index..]
            .find("\n}")
            .map_or(file.len(), |end| index + end);
        let shown = &file[index..end];
        let mut from = 0;
        while let Some(start) = shown[from..].find('"').map(|at| from + at) {
            let mut escaped = false;
            let length = shown[start + 1..]
                .find(|c| {
                    let ends = c == '"' && !escaped;
                    escaped = c == '\\' && !escaped;
                    ends
                })
                .unwrap();
            let text = literal(&shown[start..]).unwrap();
            // Not the joints between the parts of a list.
            if text.contains(|c: char| c.is_ascii_alphabetic()) {
                found.push(("shown".into(), text));
            }
            from = start + length + 2;
        }
    }
    found
}

/// A text as the player gets it, with something in every gap.
fn filled(text: &str) -> String {
    let mut filled = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        let (name, after) = after.split_once('}').unwrap();
        filled.push_str(before);
        filled.push_str(match name {
            "missing" if text.starts_with("Missing") => "Robotics Factory level 2 (current 1)",
            "missing" => "5 metal",
            "reason" => "is in use",
            // One of galaxy, system and position.
            "" if text.starts_with("{} must be") => "system",
            _ => "7",
        });
        rest = after;
    }
    filled + rest
}

fn is_code(text: &str) -> bool {
    text.chars().all(|c| c.is_ascii_lowercase() || c == '_')
}

/// Codes with an English text on the site.
fn told() -> BTreeSet<String> {
    ["refusals", "shell", "commerce", "social"]
        .iter()
        .flat_map(|area| {
            let path = crates().join(format!("app-web-frontend/locales/en-US/{area}.json"));
            let texts: BTreeMap<String, serde_json::Value> =
                serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            texts.into_keys().collect::<Vec<_>>()
        })
        .filter_map(|key| {
            let (area, rest) = key.split_once('.')?;
            let code = if area == "refusals" {
                rest
            } else {
                rest.strip_prefix("error.")?
            };
            Some(code.to_string())
        })
        .collect()
}

/// What stands behind the texts the routes build around the word of a rule.
fn possible_answers(word: &str, text: &str) -> Vec<String> {
    let filled = filled(text);
    let mut answers = vec![filled.clone()];
    if word == "NotFound" {
        answers.push(format!("{filled} not found"));
    }
    answers
}

#[test]
fn every_refusal_has_a_code_and_an_english_text() {
    let told = told();
    let mut files = Vec::new();
    for route in ROUTES {
        rust_files(
            &crates().join("app-api-gateway/src/routes").join(route),
            &mut files,
        );
    }
    for rule in RULES {
        rust_files(&crates().join(rule), &mut files);
    }
    let exempt: BTreeSet<&str> = NOT_FOR_PLAYERS.iter().map(|(text, _)| *text).collect();
    let mut seen = 0;
    let mut used = BTreeSet::new();
    let mut missing = Vec::new();
    for path in files {
        let source = std::fs::read_to_string(&path)
            .unwrap()
            .replace("\r\n", "\n");
        let source = source.split("\n#[cfg(test)]\nmod ").next().unwrap();
        for (word, text) in refusals_of(source) {
            seen += 1;
            if let Some(known) = exempt.get(text.as_str()) {
                used.insert(*known);
                continue;
            }
            // A single word names a field, which the routes put into a sentence.
            let is_word = !text.contains(' ') && !text.contains('{');
            let known = if is_code(&text)
                && matches!(
                    &*word,
                    "Conflict" | "Refused" | "forbidden" | "refusal" | "refuse"
                ) {
                told.contains(&text)
            } else {
                possible_answers(&word, &text)
                    .iter()
                    .any(|answer| refusals::lookup(answer).is_some())
                    || (is_word && matches!(&*word, "Invalid" | "NotFound"))
                    || word == "shown" && text.starts_with('{')
            };
            if !known {
                missing.push(format!("{}: {word}({text:?})", path.display()));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "no code or no text:\n{}",
        missing.join("\n")
    );
    assert!(seen > 400, "the walk found only {seen} refusals");
    let idle: Vec<_> = exempt.difference(&used).collect();
    assert!(idle.is_empty(), "no longer refused: {idle:?}");
}

/// Codes that a route writes itself, beside the table. `universe.rs` is not
/// walked, because all but these are for staff.
#[test]
fn codes_written_by_the_routes_have_an_english_text() {
    let told = told();
    for (route, codes) in [
        ("ads", &["consent_changed"][..]),
        (
            "mcp",
            &[
                "invalid_request",
                "session_over",
                "token_days_invalid",
                "token_name_invalid",
                "token_not_found",
                "token_scopes_missing",
                "too_many_tokens",
            ],
        ),
        (
            "universe",
            &[
                "universe_closed",
                "universe_maintenance",
                "universe_merging",
                "universe_not_open",
            ],
        ),
    ] {
        let path = crates().join(format!("app-api-gateway/src/routes/{route}.rs"));
        let source = std::fs::read_to_string(path).unwrap();
        for code in codes {
            assert!(source.contains(&format!("\"{code}\"")), "{route}: {code}");
            assert!(told.contains(*code), "{code} has no text");
        }
    }
}

/// Where the walk cannot see the text: it comes from another crate, or a more
/// general text stands behind it in the table.
#[test]
fn signing_in_and_up_is_refused_with_a_code_of_its_own() {
    let code = |text: &str| refusals::lookup(text).map(|(code, _)| code);
    for (password, expected) in [
        ("Short1", "password_too_short"),
        ("longenough1", "password_needs_upper"),
        ("LONGENOUGH1", "password_needs_lower"),
        ("LongEnough", "password_needs_digit"),
    ] {
        let refused = platform_auth::validate_password_strength(password).unwrap_err();
        assert_eq!(code(&refused.to_string()), Some(expected), "{password}");
    }
    assert_eq!(code("Invalid email or password"), Some("credentials_wrong"));
    assert_eq!(code("Invalid refresh token"), Some("session_over"));
    assert_eq!(code("Invalid session id"), Some("invalid_request"));
}

#[test]
fn every_code_of_the_table_has_an_english_text() {
    let told = told();
    let silent: Vec<_> = refusals::codes()
        .into_iter()
        .filter(|code| !told.contains(*code))
        .collect();
    assert!(silent.is_empty(), "{silent:?}");
}

#[test]
fn the_walk_finds_what_it_should() {
    let found = refusals_of(
        "const NONE: &str = \"No\";\nfn a() { conflict(NONE); bad_request(&format!(\"Only {x} \\\n    here\")); }",
    );
    let texts: Vec<_> = found.iter().map(|(_, text)| text.as_str()).collect();
    assert_eq!(texts, ["No", "Only {x} here"]);
}
