//! Nothing that runs outside of a container listens on all addresses: nobody else
//! should reach it, and Windows asks an administrator about every such program.
//! Services ask `platform_observability::listen_address`; tests use 127.0.0.1.

use std::path::{Path, PathBuf};

use platform_testkit::listening;

/// These do not listen there, or run in a container.
const ALLOWED: &[&str] = &[
    // Names the address for the images.
    "crates/platform-observability/src/listen.rs",
    // Reads what Docker prints.
    "crates/platform-testkit/src/server.rs",
    "crates/platform-testkit/tests/loopback.rs",
    // The command for operators listens nowhere: it only looks whether a port of this
    // machine is free, on 127.0.0.1. These read, check and explain the PORTS that the
    // operator chose for Docker; an example of one stands in a text or a test.
    "crates/universus-cli/src/compose.rs",
    "crates/universus-cli/src/reach.rs",
    "crates/universus-cli/src/settings.rs",
    // Runs in a container only (tests/e2e/compose.yml).
    "tests/e2e/imitations.mjs",
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sources(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if !matches!(name.as_str(), "node_modules" | "target") {
                sources(&path, found);
            }
        } else if [".rs", ".mjs", ".js", ".cjs", ".ps1", ".sh", ".py"]
            .iter()
            .any(|ending| name.ends_with(ending))
        {
            found.push(path);
        }
    }
}

/// What is wrong in a source file, if anything.
fn listens_everywhere(source: &str) -> Option<String> {
    let plain: String = source.split_whitespace().collect();
    for everywhere in [
        "[0,0,0,0]",
        "from(([0;4],",
        "Addr::UNSPECIFIED",
        "IPAddress]::Any",
    ] {
        if plain.contains(everywhere) {
            return Some(everywhere.to_string());
        }
    }
    // An address with a port, or one that is given to a call that listens.
    let port = plain
        .match_indices("0.0.0.0:")
        .map(|(at, all)| &plain[at + all.len()..])
        .any(|rest| rest.starts_with(|next: char| next.is_ascii_digit() || next == '{'));
    if port || plain.contains("[::]:") {
        return Some("0.0.0.0 with a port".to_string());
    }
    for call in ["bind(", ".listen("] {
        for (at, _) in plain.match_indices(call) {
            let rest: String = plain[at..].chars().take(60).collect();
            if rest.contains("\"0.0.0.0\"") || rest.contains("'0.0.0.0'") {
                return Some(rest);
            }
            // Node listens on all addresses unless it gets one.
            let node = call == ".listen(" && !rest.starts_with(".listen()");
            if node && !rest.contains("127.0.0.1") {
                return Some(rest);
            }
        }
    }
    None
}

#[test]
fn no_source_listens_on_all_addresses() {
    let mut files = Vec::new();
    for folder in ["crates", "tests", "scripts"] {
        sources(&root().join(folder), &mut files);
    }
    assert!(files.len() > 500, "only {} files", files.len());
    let root = root();
    let mut faults = Vec::new();
    for file in files {
        let name = file.strip_prefix(&root).unwrap().to_string_lossy();
        let name = name.replace('\\', "/");
        if ALLOWED.contains(&name.as_str()) {
            continue;
        }
        let source = std::fs::read_to_string(&file).unwrap();
        if let Some(fault) = listens_everywhere(&source) {
            faults.push(format!("{name}: {fault}"));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[test]
fn the_search_finds_every_way_to_do_it() {
    for wrong in [
        "SocketAddr::from(([0, 0, 0, 0], port))",
        "SocketAddr::from((\n    [0, 0, 0, 0],\n    port,\n))",
        "SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))",
        "TcpListener::bind(\"0.0.0.0:0\")",
        "TcpListener::bind((\"0.0.0.0\", port))",
        "TcpListener::bind(format!(\"0.0.0.0:{port}\"))",
        "server.listen(0, resolve)",
        "server.listen(8080, '0.0.0.0')",
    ] {
        assert!(listens_everywhere(wrong).is_some(), "{wrong}");
    }
    for right in [
        "TcpListener::bind(\"127.0.0.1:0\")",
        "server.listen(0, '127.0.0.1', resolve)",
        "[\"10.0.0.0/8\"]",
    ] {
        assert_eq!(listens_everywhere(right), None, "{right}");
    }
}

/// The tables of the system are read rightly, or the check of the services would
/// see nothing.
#[test]
fn the_ports_of_a_process_are_found() {
    let mine = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = mine.local_addr().unwrap();
    assert!(listening(std::process::id()).contains(&address));
    drop(mine);
    assert!(!listening(std::process::id()).contains(&address));
}

/// The images must say so, as the services do not by themselves.
#[test]
fn a_container_is_reached_from_outside() {
    let image = std::fs::read_to_string(root().join("crates/Dockerfile.service")).unwrap();
    let runtime = &image[image.find(" AS runtime").unwrap()..];
    assert!(runtime.contains("LISTEN_ADDRESS=0.0.0.0"));
}
