#!/bin/sh
# Run a cargo command against a disposable PostgreSQL that this script starts.
#
#   scripts/test/pg-harness.sh                                   all database tests
#   scripts/test/pg-harness.sh cargo test --locked -p platform-db
#
# Known failures are listed in crates/platform-testkit/known-failures.txt.
# The container ends with the runner, so there is nothing to clean up, and any
# number of runs can go on at the same time.
set -eu

cd "$(dirname -- "$0")/../.."
cargo build --quiet --locked -p platform-testkit --bin pg-harness

# Run a copy: Windows cannot relink a program that is running, and the command
# below may rebuild this one.
directory=$(mktemp -d)
trap 'rm -rf "$directory"' EXIT
trap 'exit 130' HUP INT TERM
target=$(cargo metadata --locked --no-deps --format-version 1 | node -p '
    const path = require("node:path")
    const metadata = JSON.parse(require("node:fs").readFileSync(0, "utf8"))
    metadata.target_directory.split(path.sep).join(path.posix.sep)')
runner=$target/debug/pg-harness
if [ -f "$runner.exe" ]; then
    cp "$runner.exe" "$directory/pg-harness.exe"
else
    cp "$runner" "$directory/pg-harness"
fi

status=0
"$directory/pg-harness" "$@" || status=$?
exit "$status"
