# Developing Universus

Start with [local multiplayer](local-multiplayer.md) and a disposable universe with fictional players.

## How it is built

Each Rust service runs as a separate program. PostgreSQL stores game state. The browser requests actions and the server calculates costs, durations and outcomes.

```mermaid
flowchart LR
    player([Player]) --> site[Player site]
    helper([AI assistant]) --> mcp[MCP gateway]
    staff([Staff]) --> admin[Admin site]

    site --> api[API gateway]
    site --> live[Realtime gateway]
    admin --> adminapi[Admin API]

    api --> db[(PostgreSQL<br/>one or several)]
    live --> db
    mcp --> db
    adminapi --> db
    workers[Workers<br/>fleets and queues, mail, pictures,<br/>privacy, bots, moves] --> db
```

| Folder | What is in it |
| --- | --- |
| `crates/` | All programs and rules. `app-*` are the services, `game-*` the rules of the game, `platform-*` shared parts, `adapter-*` the connections to outside providers |
| `database/` | The schema in numbered steps, the program that applies them, and the backups |
| `specification/` | What the game must do, and the test of each rule |
| `docs/` | Guides for operators, staff and developers |
| `scripts/` | Deployment, restoring, the database for tests, checks |
| `tests/` | Tests that need several programs or a browser |
| `observability-service/` | Dashboards and alerts |

More in [Architecture](architecture.md) and [Crates](../specification/spec-rust-crate-partition.md).

## Making a change

### Keeping builds small

Development and test builds keep assertions and overflow checks. They omit debug symbols and incremental state by default. To debug a specific run, set `CARGO_PROFILE_DEV_DEBUG=2` or `CARGO_PROFILE_TEST_DEBUG=2` in that shell. Release settings are unchanged.

Use the main checkout's `target` directory for local builds from trusted worktrees and the load workspace. Set `CARGO_TARGET_DIR` to its absolute path in the development shell. Cargo serializes competing builds. Copy a long-running executable to a temporary directory before running another build on Windows. Keep saved games, logs, patches and reports outside the build directory.

Run `cargo metadata --no-deps --format-version 1` to check `target_directory`. To reclaim generated debug files, stop builds and running test programs, verify the directory and run `cargo clean --profile dev`. Keep release packaging and untrusted checkouts isolated.

### Workflow

See the [contribution guide](../contributing.md), [code of conduct](../code_of_conduct.md) and [support options](../support.md). Use the [issue forms](https://github.com/supermarsx/universus/issues/new/choose) for public bugs and suggestions.

You need Rust through [rustup](https://rustup.rs/), which installs the version that `rust-toolchain.toml` names, Node 24 for the scripts of the pages, and Docker for tests with a database.

1. Branch from `main` and keep each pull request focused. Describe the player or operator problem and how to reproduce it.
2. Keep the [game rules](../specification/spec.md) and [test index](../specification/requirement-tests.md) in sync with behavior. Add a regression test that fails before the fix.
3. Put new schema steps in `database/sql/steps`. Preserve released steps, account for existing installations and check privacy inventory, backups and recovery. Update the readiness version and step count when adding a step.
4. For visible changes, update all affected locales. Check narrow screens, keyboard focus, light and dark themes and reduced motion. For a privileged action test denial, audit records, universe isolation and retry behavior.
5. For payments use test providers. Check cancellation and duplicate delivery without spending real money.

## Verification

Run these checks before pushing.

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
bash scripts/test/pg-harness.sh cargo test --workspace --locked
node --test crates/app-web-frontend/tests/client/*.test.mjs crates/app-admin-web/tests/*.test.mjs
node scripts/check-documents.mjs
```

The test harness creates a temporary PostgreSQL instance and removes it when the run ends. In PowerShell use `scripts/test/pg-harness.ps1`. To test one crate, replace `--workspace` with `-p platform-db` or the crate you changed. After a schema change, also run `database/scripts/test-migrations.sh`. Its first lines list the prerequisites.

## Common changes

**Game rules.** Find the rule ID, such as `FLT-004`, in the [specification](../specification/spec.md). Update its test in the [test index](../specification/requirement-tests.md). The document checker flags missing entries and broken references.

**Translations.** Copy the `en-US` locale in both web crates and follow the [glossary](../crates/app-web-frontend/locales/GLOSSARY.md). Search for `it-IT` to find where the player site, staff site, messages and universe settings register languages.

**Ships and defences.** Search for `light_fighter` to trace an existing unit. Define costs, strength and requirements in `crates/game-economy/src/units.rs` and engines in `crates/game-fleet`. Add a migration, artwork and a name in every language.

## Security

[Report vulnerabilities privately](../security.md). Keep passwords, keys, `.env`, `secrets/`, backups, player data and private server details out of Git. Configure a [list of private words](../deploy/behind-proxy/README.md#before-you-upload-changes) and run `bash scripts/deploy/check-public.sh --install-hook` to check before each push.
