# Contributing to Universus

Read the [code of conduct](code_of_conduct.md). Report vulnerabilities through the [private security process](security.md). For routine bugs and proposals use the [issue forms](https://github.com/supermarsx/universus/issues/new/choose). Search existing reports first.

## Local setup

Follow the [local setup](readme.md#try-it-on-your-machine) and [development instructions](readme.md#change-it). Use a throwaway universe with fictional accounts. Keep secrets and private addresses outside Git. Never run tests against player data.

## Making a change

1. Branch from `main` and keep each pull request focused. Describe the player or operator problem and how to reproduce it.
2. Keep the [game rules](specification/spec.md) and [test index](specification/requirement-tests.md) in sync with behavior. Add a regression test that fails before the fix.
3. Put new schema steps in `database/sql/steps`. Preserve released steps, account for existing installations and check privacy inventory, backups and recovery. Update the readiness version and step count when adding a step.
4. For visible changes, update all affected locales. Check narrow screens, keyboard focus, light and dark themes and reduced motion. For a privileged action test denial, audit records, universe isolation and retry behavior.
5. For payments use test providers. Check cancellation and duplicate delivery without spending real money.

## Verification

Run the tests for your change first. The [CI workflow](.github/workflows/ci.yml) defines the wider checks.

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
bash scripts/test/pg-harness.sh cargo test --workspace --locked
node --test crates/app-web-frontend/tests/client/*.test.mjs crates/app-admin-web/tests/*.test.mjs
node scripts/check-documents.mjs
```

PowerShell users can use `scripts/test/pg-harness.ps1`. For schema changes also run `database/scripts/test-migrations.sh` following the instructions in that file.

Open a pull request against `main`. Summarize the result, list the checks you ran and identify gaps. Include sanitized screenshots for UI changes and rollout or rollback notes when operators need to act.
