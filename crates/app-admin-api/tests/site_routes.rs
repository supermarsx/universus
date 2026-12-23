//! Staff can do on the admin site whatever the admin API can do: every route is
//! called by one of its pages, or stands below with the reason why it is not.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Routes that rightly have no page, and why.
const WITHOUT_A_PAGE: &[(&str, &str)] = &[
    ("GET /health", "for the machine that starts the service"),
    ("GET /ready", "for the machine that sends it requests"),
    ("GET /status", "for the monitoring"),
    (
        "GET /api/admin/site-address",
        "the admin site itself asks for it as a service, not a page",
    ),
    (
        "GET /api/admin/mcp/requests",
        "an assistant looks after its own requests; people use /approvals",
    ),
    (
        "GET /api/admin/mcp/requests/:id",
        "an assistant looks after its own requests; people use /approvals",
    ),
    (
        "POST /api/admin/settings",
        "the same as PATCH, which the page uses",
    ),
    (
        "GET /api/admin/maintenance",
        "for assistants; /universes shows the state of every universe",
    ),
    (
        "POST /api/admin/maintenance/start",
        "for assistants; /universes makes the same change of state",
    ),
    (
        "POST /api/admin/maintenance/stop",
        "for assistants; /universes makes the same change of state",
    ),
    (
        "GET /api/admin/shards/moves/:move_id",
        "the same row as in GET /api/admin/shards, which the page reads",
    ),
];

/// Work that is not done: these need a page and have none. Nothing is added
/// here without a decision of the owner; whoever builds the page removes it.
const PAGE_IS_MISSING: &[&str] = &[
    "GET /api/admin/status",
    "POST /api/admin/status/incidents",
    "PATCH /api/admin/status/incidents/:id",
    "GET /api/admin/monitoring",
    "GET /api/admin/analytics",
    "GET /api/admin/mcp/users/:id/tokens",
    "POST /api/admin/mcp/users/:id/tokens/revoke",
    "POST /api/admin/privacy/bot-removals/approval",
    "GET /api/admin/events",
];

const START: &str = "/api/admin/";

/// A request as a script writes it.
struct Call {
    methods: Vec<String>,
    /// The parts of the path. A `${...}` in it is kept as it is written.
    path: Vec<String>,
    place: String,
}

/// Where the bracket that is open at `from` closes.
fn closing(text: &str, from: usize) -> usize {
    let mut depth = 0;
    for (at, letter) in text[from..].char_indices() {
        match letter {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => return from + at,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    text.len()
}

/// The address that begins at `from`, without its query, and where it ends.
fn address(text: &str, from: usize) -> (String, usize) {
    let mut at = from;
    while let Some(letter) = text[at..].chars().next() {
        if text[at..].starts_with("${") {
            at = closing(text, at + 2) + 1;
            continue;
        }
        if "'`\"?".contains(letter) || letter.is_whitespace() {
            break;
        }
        at += letter.len_utf8();
    }
    (text[from..at].to_string(), at)
}

/// Splits at the slashes that are not inside `${...}`.
fn parts(address: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut at = 1;
    while let Some(letter) = address[at..].chars().next() {
        let end = if address[at..].starts_with("${") {
            closing(address, at + 2) + 1
        } else {
            at + letter.len_utf8()
        };
        if letter == '/' {
            parts.push(String::new());
        } else {
            parts.last_mut().unwrap().push_str(&address[at..end]);
        }
        at = end;
    }
    parts
}

/// The words between single quotes that are methods.
fn methods_in(text: &str) -> Vec<String> {
    text.split('\'')
        .skip(1)
        .step_by(2)
        .filter(|word| ["GET", "POST", "PUT", "PATCH", "DELETE"].contains(word))
        .map(str::to_string)
        .collect()
}

fn calls_of(script: &str, name: &str) -> Vec<Call> {
    let mut calls = Vec::new();
    for (from, _) in script.match_indices(START) {
        let line = script[..from].rfind('\n').map_or(0, |end| end + 1);
        let before = script[line..from].trim_start();
        if before.starts_with("//") || before.starts_with('*') || before.starts_with("/*") {
            continue;
        }
        let (address, end) = address(script, from);
        let rest = &script[end..closing(script, end)];
        let given = rest
            .split_once("method:")
            .map(|(_, given)| methods_in(given.split([',', '}', '\n']).next().unwrap()));
        let before = before.trim_end_matches(['\'', '`', '"']);
        let methods = given.unwrap_or_else(|| {
            // The dialogs for changes send POST unless they are told otherwise.
            let changes = ["path: ", "change(", "act("];
            let method = if changes.iter().any(|call| before.ends_with(call)) {
                "POST"
            } else {
                "GET"
            };
            vec![method.to_string()]
        });
        let place = format!("{name}:{}", script[..from].matches('\n').count() + 1);
        assert!(!methods.is_empty(), "{place}: the method cannot be read");

        let mut path = parts(&address);
        let last = path.last_mut().unwrap();
        // `cases${search(...)}` ends in a query, `campaigns${id ? `/${id}` : ''}`
        // in one more part, or in nothing.
        if let Some(hole) = last.find("${").filter(|at| *at > 0) {
            let has_a_part = last[hole..].contains("`/${");
            let added = last.split_off(hole);
            if has_a_part {
                let mut longer = path.clone();
                longer.push(added);
                calls.push(Call {
                    methods: methods.clone(),
                    path: longer,
                    place: place.clone(),
                });
            }
        }
        calls.push(Call {
            methods,
            path,
            place,
        });
    }
    calls
}

/// Whether the call can be for this route. A part that the script fills in fits
/// a parameter. It fits a fixed word only if the script knows that word.
fn fits(call: &Call, script: &str, method: &str, path: &str) -> bool {
    let wanted: Vec<_> = path[1..].split('/').collect();
    let knows = |word: &str| {
        script.contains(&format!("'{word}'")) || script.contains(&format!("[\"{word}\"]"))
    };
    call.methods.iter().any(|one| one == method)
        && call.path.len() == wanted.len()
        && call.path.iter().zip(wanted).all(|(called, wanted)| {
            let filled_in = called.contains("${");
            if wanted.starts_with(':') {
                filled_in
            } else {
                called == wanted || (filled_in && knows(wanted))
            }
        })
}

fn scripts() -> Vec<(String, String)> {
    fn walk(folder: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, found);
            } else if path.extension().is_some_and(|kind| kind == "js") {
                found.push(path);
            }
        }
    }
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../app-admin-web/src/client");
    let mut found = Vec::new();
    walk(&folder, &mut found);
    found.sort();
    found
        .into_iter()
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read_to_string(path).unwrap())
        })
        .collect()
}

#[test]
fn every_route_has_a_page_or_a_reason() {
    let scripts = scripts();
    let calls: Vec<_> = scripts
        .iter()
        .flat_map(|(name, script)| {
            calls_of(script, name)
                .into_iter()
                .map(move |call| (call, script.as_str()))
        })
        .collect();
    assert!(calls.len() > 150, "the walk found only {}", calls.len());
    let routes: Vec<_> = app_admin_api::route_policies()
        .iter()
        .map(|policy| (policy.method.to_string(), policy.path.to_string()))
        .collect();

    let unused: BTreeSet<String> = routes
        .iter()
        .filter(|(method, path)| {
            !calls
                .iter()
                .any(|(call, script)| fits(call, script, method, path))
        })
        .map(|(method, path)| format!("{method} {path}"))
        .collect();
    let excused: BTreeSet<String> = WITHOUT_A_PAGE
        .iter()
        .map(|(route, _)| route)
        .chain(PAGE_IS_MISSING)
        .map(|route| route.to_string())
        .collect();
    assert_eq!(
        excused.len(),
        WITHOUT_A_PAGE.len() + PAGE_IS_MISSING.len(),
        "a route stands in both lists or twice"
    );
    let new: Vec<_> = unused.difference(&excused).collect();
    assert!(
        new.is_empty(),
        "no page calls these routes; build one, or say above why there is none: {new:#?}"
    );
    let stale: Vec<_> = excused.difference(&unused).collect();
    assert!(
        stale.is_empty(),
        "these have a page or no longer exist, so they need no excuse: {stale:#?}"
    );

    // The other way round: a page must not call what is not there.
    let lost: Vec<_> = calls
        .iter()
        .filter(|(call, script)| {
            !routes
                .iter()
                .any(|(method, path)| fits(call, script, method, path))
        })
        .map(|(call, _)| format!("{} {:?} {}", call.place, call.methods, call.path.join("/")))
        .collect();
    assert!(lost.is_empty(), "no route answers these calls: {lost:#?}");
}

/// The walk must see a route that nothing calls, however the calls are written.
#[test]
fn the_walk_reads_calls_as_the_pages_write_them() {
    let script = r#"
  // staffApi('/api/admin/comment')
  staffApi('/api/admin/plain');
  staffApi(`/api/admin/list${search({ from, limit })}`);
  change(`/api/admin/users/${Number(row.id)}/warn`, {});
  request: () => ({ path: `/api/admin/things/${ids.find((id) => id === `${x}`)}`, method: 'PUT', body: {} })
  request: () => ({ path: `/api/admin/adverts${id ? `/${id}` : ''}`, method: id ? 'PUT' : 'POST', body })
  const verbs = { on: 'pause' };
  request: () => ({ path: `/api/admin/bots/${id}/${verb}` })
"#;
    let calls = calls_of(script, "sample.js");
    let served = |method: &str, path: &str| {
        calls
            .iter()
            .any(|call| fits(call, script, method, &format!("/api/admin/{path}")))
    };
    for (method, path) in [
        ("GET", "plain"),
        ("GET", "list"),
        ("POST", "users/:id/warn"),
        ("PUT", "things/:id"),
        ("PUT", "adverts/:id"),
        ("POST", "adverts"),
        ("POST", "bots/:id/pause"),
    ] {
        assert!(served(method, path), "{method} {path}");
    }
    for (method, path) in [
        ("GET", "comment"),
        ("POST", "plain"),
        ("GET", "users/:id/warn"),
        ("POST", "users/:id/block"),
        // Filled in, but no word the script knows.
        ("POST", "bots/:id/remove"),
        ("POST", "bots/overview"),
    ] {
        assert!(!served(method, path), "{method} {path}");
    }
}
