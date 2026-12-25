//! The rules for crates in `specification/spec-rust-crate-partition.md`, read
//! from the manifests and the sources (ARC-005).

use std::fs;
use std::path::{Path, PathBuf};

/// What a rules crate may use besides other rules crates: no database, no
/// network, no runtime.
const PURE: &[&str] = &[
    "anyhow",
    "image",
    "serde",
    "serde_json",
    "sha2",
    "unicode-normalization",
];

/// What only the programs of a rules crate (`src/bin`) may use. `draw_objects` packs
/// the drawn pictures of the game's objects as WebP: a pure change of bytes, run by
/// hand, and no rule of the game sees it.
const ONLY_IN_PROGRAMS: &[(&str, &str)] = &[("game-object-visuals", "webp")];

/// Why each is allowed is said in the specification.
const ADAPTERS_OF_PLATFORM: &[(&str, &str)] = &[
    ("platform-db", "adapter-provider-bot"),
    ("platform-db", "adapter-provider-payments"),
];

const CLOCKS: &[&str] = &[
    "SystemTime::now",
    "Instant::now",
    "Utc::now",
    "Local::now",
    "now_utc(",
];

fn crates() -> Vec<(String, PathBuf)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut found = fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.join("Cargo.toml").is_file())
        .map(|path| {
            (
                path.file_name().unwrap().to_str().unwrap().to_string(),
                path,
            )
        })
        .collect::<Vec<_>>();
    found.sort();
    assert!(found.len() > 40, "{} crates", found.len());
    found
}

/// The names under `[dependencies]` and `[build-dependencies]`, not those that
/// only tests use.
fn dependencies(directory: &Path) -> Vec<String> {
    let manifest = fs::read_to_string(directory.join("Cargo.toml")).unwrap();
    let mut counts = false;
    let mut names = Vec::new();
    for line in manifest.lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[') {
            let section = section.trim_end_matches(']');
            let (kind, name) = section
                .split_once("dependencies.")
                .map_or((section, None), |(_, name)| ("dependencies", Some(name)));
            counts = kind.ends_with("dependencies") && !section.contains("dev-dependencies");
            names.extend(name.filter(|_| counts).map(str::to_string));
            counts &= name.is_none();
        } else if counts && !line.starts_with('#') {
            if let Some((name, _)) = line.split_once(['=', '.']) {
                names.push(name.trim().to_string());
            }
        }
    }
    names
}

fn sources(directory: &Path, into: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, into);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            into.push(path);
        }
    }
}

#[test]
fn arc_005_rules_use_no_database_no_network_and_no_clock() {
    let mut wrong = Vec::new();
    for (name, directory) in crates()
        .into_iter()
        .filter(|(name, _)| name.starts_with("game-"))
    {
        let for_programs = |used: &str| ONLY_IN_PROGRAMS.contains(&(name.as_str(), used));
        for used in dependencies(&directory) {
            if !used.starts_with("game-") && !PURE.contains(&used.as_str()) && !for_programs(&used)
            {
                wrong.push(format!("{name} uses {used}"));
            }
        }
        let mut files = Vec::new();
        sources(&directory.join("src"), &mut files);
        // Programs that somebody runs by hand to look at pictures may take the time.
        for file in files.iter().filter(|file| {
            !file
                .components()
                .any(|part| part.as_os_str() == std::ffi::OsStr::new("bin"))
        }) {
            let text = fs::read_to_string(file).unwrap();
            for clock in CLOCKS.iter().filter(|clock| text.contains(**clock)) {
                wrong.push(format!("{} reads {clock}", file.display()));
            }
            for (_, used) in ONLY_IN_PROGRAMS.iter().filter(|(owner, used)| {
                *owner == name && text.contains(&format!("{}::", used.replace('-', "_")))
            }) {
                wrong.push(format!("{} uses {used}", file.display()));
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn shared_crates_use_no_program_and_only_the_named_adapters() {
    let mut adapters = Vec::new();
    for (name, directory) in crates()
        .into_iter()
        .filter(|(name, _)| name.starts_with("platform-"))
    {
        for used in dependencies(&directory) {
            assert!(!used.starts_with("app-"), "{name} uses {used}");
            if used.starts_with("adapter-") {
                adapters.push((name.clone(), used));
            }
        }
    }
    adapters.sort();
    let allowed = ADAPTERS_OF_PLATFORM
        .iter()
        .map(|(name, used)| (name.to_string(), used.to_string()))
        .collect::<Vec<_>>();
    assert_eq!(adapters, allowed);
}
