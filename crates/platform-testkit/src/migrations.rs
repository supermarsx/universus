//! The canonical migration files on disk. They are applied only by the real
//! `database/scripts/migrate-db.sh`, inside the container.

use std::path::{Path, PathBuf};

pub(crate) fn database_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../database")
}

/// `(version, file name)` for every step on disk, in the order they are applied.
pub fn steps_on_disk() -> Vec<(u32, String)> {
    let dir = database_dir().join("sql/steps");
    let mut steps = std::fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("read {}: {error}", dir.display()))
        .map(|entry| {
            entry
                .expect("read migration entry")
                .file_name()
                .into_string()
                .expect("UTF-8 migration filename")
        })
        .filter(|name| name.ends_with(".sql"))
        .map(|name| {
            let version = name
                .split_once('_')
                .and_then(|(version, _)| version.parse().ok())
                .unwrap_or_else(|| panic!("migration filename without a version: {name}"));
            (version, name)
        })
        .collect::<Vec<_>>();
    steps.sort();
    steps
}

/// Copy the runner and steps to `target` with LF line endings. A Windows
/// checkout may have CRLF, which `sh` cannot run and which would change the
/// recorded checksums.
pub(crate) fn stage(target: &Path) -> crate::Result<()> {
    let source = database_dir();
    let copy = |relative: &str| -> std::io::Result<()> {
        let bytes = std::fs::read(source.join(relative))?;
        let mut normalized = Vec::with_capacity(bytes.len());
        for (index, byte) in bytes.iter().enumerate() {
            if *byte == b'\r' && bytes.get(index + 1) == Some(&b'\n') {
                continue;
            }
            normalized.push(*byte);
        }
        let destination = target.join(relative);
        std::fs::create_dir_all(destination.parent().expect("staged file has a parent"))?;
        std::fs::write(destination, normalized)
    };
    copy("scripts/migrate-db.sh").map_err(|error| format!("stage migrate-db.sh: {error}"))?;
    for (_, name) in steps_on_disk() {
        copy(&format!("sql/steps/{name}")).map_err(|error| format!("stage {name}: {error}"))?;
    }
    Ok(())
}
