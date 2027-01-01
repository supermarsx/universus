<#
.SYNOPSIS
Run a cargo command against a disposable PostgreSQL that this script starts.

.EXAMPLE
scripts/test/pg-harness.ps1
All database tests.

.EXAMPLE
scripts/test/pg-harness.ps1 cargo test --locked -p platform-db

.NOTES
Known failures are listed in crates/platform-testkit/known-failures.txt.
The container ends with the runner, so there is nothing to clean up, and any
number of runs can go on at the same time.

Quote a separator when calling from a PowerShell prompt, which drops a bare one:
scripts/test/pg-harness.ps1 cargo test --locked -p platform-db '--' --test-threads=1
#>
# No param block: every argument, including -p and --, belongs to the command.
$ErrorActionPreference = 'Stop'
$command = $args
$status = 1
$directory = Join-Path ([IO.Path]::GetTempPath()) "pg-harness-$([Guid]::NewGuid().ToString('N'))"
Push-Location (Join-Path $PSScriptRoot '../..')
try {
    cargo build --quiet --locked -p platform-testkit --bin pg-harness
    if ($LASTEXITCODE -ne 0) { throw "building pg-harness failed ($LASTEXITCODE)" }

    # Run a copy: Windows cannot relink a program that is running, and the
    # command below may rebuild this one.
    $target = (cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json).target_directory
    if ($LASTEXITCODE -ne 0 -or !$target) { throw 'Could not locate the Cargo build directory' }
    $name = if ($IsWindows -or $env:OS -eq 'Windows_NT') { 'pg-harness.exe' } else { 'pg-harness' }
    New-Item -ItemType Directory -Path $directory | Out-Null
    Copy-Item (Join-Path $target "debug/$name") $directory
    & (Join-Path $directory $name) @command
    $status = $LASTEXITCODE
}
finally {
    Pop-Location
    if (Test-Path $directory) { Remove-Item -Recurse -Force $directory }
}
exit $status
