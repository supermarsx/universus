# Local Rust builds

Use one Cargo target directory for Universus development and tests across trusted worktrees, agents and the load workspace. Reuse an existing shared `CARGO_TARGET_DIR` or the main checkout's `target` directory. Check `cargo metadata --no-deps --format-version 1` before building. Let Cargo serialize competing builds. Avoid creating separate target directories per task or per agent.

Keep logs, source changes, screenshots, saved games and backups outside the build cache. Keep isolated release builds, CI and untrusted checkouts separate. See [development](docs/development.md#keeping-builds-small).
