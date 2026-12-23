<#
.SYNOPSIS
Puts the present state of the code on a running installation without a pause.

.DESCRIPTION
For the installation with two containers of every service (docker-compose.scale.yml).
Builds the images, brings the database up to date, then replaces the containers one
after the other. A container is told to stop, answers what it has begun, and is
replaced; meanwhile the other one does the work. The next one follows only when the
new one is ready.

If a new container does not become ready, everything stops there: the other container
of that service still runs the old version, and the site goes on. Read its logs,
then go back to the old code and run this again.

Database steps come first, so they must suit the old version too: only add.

.EXAMPLE
pwsh scripts/deploy/staging.ps1

.EXAMPLE
pwsh scripts/deploy/staging.ps1 -Service rust-api-gateway -Force
#>
[CmdletBinding()]
param(
    # Only these services, by their names in docker-compose.yml.
    [string[]]$Service,
    # Replace containers whose image and settings are the same, too.
    [switch]$Force,
    [switch]$SkipBuild,
    [string[]]$ComposeFile = @('docker-compose.yml', 'docker-compose.scale.yml'),
    [string]$EnvFile = '.env',
    [string]$ProjectName,
    [int]$ReadyTimeoutSeconds = 180
)

$ErrorActionPreference = 'Stop'
# "pwsh staging.ps1 -Service a,b" hands over one text.
$Service = @($Service -split ',' | Where-Object { $_ })
$ComposeFile = @($ComposeFile -split ',' | Where-Object { $_ })
$root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
Push-Location $root
try {
    $compose = @('compose')
    if ($ProjectName) { $compose += '-p', $ProjectName }
    $compose += '--env-file', $EnvFile
    foreach ($file in $ComposeFile) { $compose += '-f', $file }

    function Invoke-Compose {
        & docker @compose @args
        if ($LASTEXITCODE -ne 0) { throw "docker compose $($args -join ' ') failed" }
    }

    # What others ask comes before those who ask.
    $order = @(
        'rust-realtime-gateway', 'rust-privacy-worker', 'rust-api-gateway', 'rust-admin-api',
        'rust-mcp-gateway', 'rust-bot-api', 'rust-sms-api', 'rust-email-worker',
        'rust-scheduler-worker', 'rust-bot-worker', 'rust-analytics-worker',
        'rust-notifications-worker', 'rust-chat-worker', 'rust-planet-worker',
        'rust-sharding-worker', 'rust-admin-web', 'rust-web-frontend'
    )
    $defined = @(Invoke-Compose config --services)
    $unknown = @($defined | Where-Object { $_ -like 'rust-*' -and ($_ -replace '-2$') -notin $order })
    if ($unknown) { throw "add to the order in this script: $($unknown -join ', ')" }
    if ($Service) {
        $missing = @($Service | Where-Object { $_ -notin $order })
        if ($missing) { throw "unknown service: $($missing -join ', ')" }
        $order = @($order | Where-Object { $_ -in $Service })
    }
    $containers = @($order | ForEach-Object { "$_-2"; $_ } | Where-Object { $_ -in $defined })

    if (-not $SkipBuild) {
        Write-Host 'Building'
        Invoke-Compose build --quiet database-migrate @containers
    }

    Write-Host 'Bringing the database up to date'
    Invoke-Compose up --no-deps --no-build --force-recreate --exit-code-from database-migrate database-migrate

    foreach ($name in $containers) {
        $before = @(Invoke-Compose ps --quiet $name)
        $options = @('up', '-d', '--no-deps', '--no-build', '--wait',
            '--wait-timeout', $ReadyTimeoutSeconds)
        if ($Force) { $options += '--force-recreate' }
        try { Invoke-Compose @options $name }
        catch {
            & docker @compose logs --tail 30 $name
            throw "$name did not become ready. The other containers were not touched after it."
        }
        $after = @(Invoke-Compose ps --quiet $name)
        if ("$before" -eq "$after") {
            Write-Host "$name is up to date"
            continue
        }
        Write-Host "$name is replaced"
        # The load balancer looks every two seconds.
        Start-Sleep -Seconds 5
    }
    Write-Host 'Done'
}
finally { Pop-Location }
