# Resolves commands to run the consensus/team routing/worker runtime validation suites.
# This orchestrates the suite described in docs/consensus-tests.md and docs/worker-runtime-tests.md.
param(
  [switch]$NoDocker
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$root = Resolve-Path (Join-Path $PSScriptRoot "..\..")
Push-Location $root
try {
  function Invoke-CommandStep {
    param([string]$Cmd, [string]$Label)
    Write-Host "[step] $Label"
    $result = & pwsh -NoProfile -ExecutionPolicy Bypass -Command $Cmd
    if ($LASTEXITCODE -ne 0) {
      throw "$Label failed: $LASTEXITCODE"
    }
  }

  Invoke-CommandStep -Cmd 'cargo test -p platform-consensus -- --test-threads 1' -Label 'platform-consensus leases'
  Invoke-CommandStep -Cmd 'cargo test -p platform-scheduler -- --test-threads 1' -Label 'platform-scheduler routing failover'
  Invoke-CommandStep -Cmd 'cargo test -p platform-worker-runtime -- --test-threads 1' -Label 'worker-runtime caps'

  Write-Host "Consensus + worker validation completed."
}
finally {
  Pop-Location
}
