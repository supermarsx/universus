<#
.SYNOPSIS
Brings the game back after a loss, or back from a failed upgrade. The same as recover.sh.

.DESCRIPTION
Run it where docker-compose.yml is, with the same .env. docs/DEPLOYMENT.md explains each step.

  recover.ps1 restore -To 2026-12-22T18:30:00Z -Identity backup-key.txt     (or -To newest)
  recover.ps1 rollback -Identity backup-key.txt                             (after a failed upgrade)
        then
  recover.ps1 settle      what happened after that moment: payments, mail, erased accounts
  recover.ps1 release     compare directory and shards, and let the services in
  docker compose up -d --wait
  recover.ps1 clean       later: delete the copies of the old databases
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory, Position = 0)][ValidateSet('restore', 'rollback', 'settle', 'release', 'clean')][string]$Command,
    [string]$To,
    [string]$Identity,
    [string]$Timeline,
    # Keep no copy of the old files.
    [switch]$DiscardOld,
    # Do not restore a second time to look things up.
    [switch]$WithoutLost,
    # When the services stopped, if that was long before this command. Numbers for new
    # accounts are skipped for the time in between.
    [string]$LostUntil,
    # If only these servers of BACKUP_SERVERS were lost. The others stay as they are.
    # Give it to settle, release and clean as well.
    [string[]]$Only
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$scripts = '/opt/universus/database/scripts/backup'

function Write-Step([string]$Text) { Write-Host "== $([DateTime]::UtcNow.ToString('HH:mm:ss')) $Text" }
function Invoke-Docker {
    & docker @args
    if ($LASTEXITCODE -ne 0) { throw "docker $($args[0..3] -join ' ') ... failed with code $LASTEXITCODE" }
}
function Invoke-Once { Invoke-Docker compose run --rm --no-deps -T @args }

$project = (& docker compose config --format json | ConvertFrom-Json).name
if (-not $project) { throw 'docker compose config names no project; run this where docker-compose.yml is' }
$scratch = "${project}_recovery_scratch"
$servers = @(Invoke-Once --entrypoint "$scripts/plan.sh" backup servers | Where-Object { $_.Trim() } | ForEach-Object {
        $name, $service = $_.Trim() -split ' '
        [pscustomobject]@{ Name = $name; Service = $service; Lost = "$project-$service-lost" }
    })
if ($servers.Count -eq 0) { throw 'BACKUP_SERVERS is empty' }
$everyServer = $servers
if ($Only) {
    $Only = @($Only -split ',')
    $unknown = $Only | Where-Object { $_ -notin $servers.Name }
    if ($unknown) { throw "BACKUP_SERVERS has no $($unknown -join ', ')" }
    $servers = @($servers | Where-Object { $_.Name -in $Only })
}
$onlyHint = if ($Only) { " -Only $($Only -join ',')" } else { '' }

# Runs `docker compose run` with other arguments for each server, all at once.
function Invoke-ForEveryServer([string]$Task, [scriptblock]$Arguments) {
    $jobs = foreach ($server in $servers) {
        $list = @(& $Arguments $server)
        Start-ThreadJob -Name $server.Name -ArgumentList $PWD.Path, $list -ScriptBlock {
            param($where, $list)
            Set-Location $where
            $PSNativeCommandUseErrorActionPreference = $false
            $output = & docker compose run @list 2>&1 | ForEach-Object { "$_" }
            [pscustomobject]@{ Code = $LASTEXITCODE; Output = $output }
        }
    }
    $failed = foreach ($job in $jobs) {
        $result = Receive-Job $job -Wait
        $result.Output | ForEach-Object { Write-Host $_ }
        if ($result.Code -ne 0) { $job.Name }
    }
    $jobs | Remove-Job
    if ($failed) { throw "$Task failed for: $($failed -join ', ')" }
}
function Remove-Lost { foreach ($server in $servers) { & docker rm -f -v $server.Lost 2>$null | Out-Null } }
function Clear-Queues {
    Invoke-Once --user root --entrypoint sh redis -c 'find /data -mindepth 1 -delete'
    Invoke-Once --user root --entrypoint sh rabbitmq -c 'find /var/lib/rabbitmq -mindepth 1 -delete'
}
# Those that were not restored too: the settling and the comparison need all.
function Start-Databases {
    $services = $everyServer.Service
    Invoke-Docker compose up -d --no-deps --wait @services
}
function Invoke-Recovery([string]$Step) {
    $env:SHARD_OWNER_DATABASES = "$(Invoke-Once --entrypoint "$scripts/plan.sh" database-migrate owners)".Trim()
    $env:DIRECTORY_OWNER_DATABASE_URL = "$(Invoke-Once --entrypoint "$scripts/plan.sh" database-migrate directory)".Trim()
    try {
        Invoke-Once -e SHARD_OWNER_DATABASES -e DIRECTORY_OWNER_DATABASE_URL -e LOST_HOST_FORMAT -e LOST_DATABASE_FORMAT rust-admin-api recovery $Step
    } finally { $env:SHARD_OWNER_DATABASES = $null; $env:DIRECTORY_OWNER_DATABASE_URL = $null }
}
function Test-Rollback {
    $service = $servers[0].Service
    $sql = "SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname LIKE '%\_before\_rollback')"
    $answer = Invoke-Once -e "ASK=$sql" --entrypoint sh $service -c "PGPASSWORD=`$POSTGRES_PASSWORD psql -X -At -h $service -U `$POSTGRES_USER -d postgres -c `"`$ASK`""
    "$answer".Trim() -eq 't'
}

if ($Command -in 'restore', 'rollback') {
    if (-not $Identity -or -not (Test-Path $Identity -PathType Leaf)) { throw '-Identity must name the file with the private key' }
    $key = "$((Resolve-Path $Identity).Path):/run/identity:ro"
}
$more = @()
if ($Timeline) { $more = '--timeline', $Timeline }

switch ($Command) {
    'restore' {
        if (-not $To) { throw '-To must be a time in UTC like 2026-12-22T18:30:00Z, or newest' }
        if ($To -eq 'newest' -and $WithoutLost) { throw '-To newest needs the second restore that -WithoutLost leaves out' }
        if ($LostUntil -and $LostUntil -notmatch '^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$') { throw '-LostUntil must be a time in UTC like 2026-12-22T18:30:00Z' }
        Write-Step 'Stopping everything'
        Remove-Lost
        Invoke-Docker compose stop
        $now = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ')
        $until = if ($LostUntil) { $LostUntil } else { $now }
        if (-not $WithoutLost) {
            Write-Step 'Restoring the newest state next to it, to look up what happened after the chosen moment'
            foreach ($server in $servers) {
                $place = "/scratch/lost-$($server.Name)"
                Invoke-Once -v "${scratch}:/scratch" --entrypoint rm $server.Service -rf $place "$place.reached"
            }
            Invoke-ForEveryServer 'lost' {
                param($server)
                '--rm', '--no-deps', '-T', '-v', "${scratch}:/scratch", '-v', $key, '--entrypoint', "$scripts/restore-server.sh",
                $server.Service, '--identity', '/run/identity', '--lost-until', $until, '--lost', '--to', 'newest',
                '--directory', "/scratch/lost-$($server.Name)"
                $more
            }
            # The last moment that every server has; whole seconds, so just before it.
            $reached = foreach ($server in $servers) {
                "$(Invoke-Once -v "${scratch}:/scratch" --entrypoint cat $server.Service "/scratch/lost-$($server.Name).reached")".Trim()
            }
            $newest = ($reached | Sort-Object | Select-Object -First 1) -replace '\.\d*Z$', 'Z'
            if (-not $newest) { throw 'no server says how far it can be restored' }
            if ($To -eq 'newest') { $To = $newest }
            # Checked while the databases are still as they were.
            if ([string]::CompareOrdinal($To, $newest) -gt 0) {
                throw "the backups of all servers reach only to $newest, not to $To. The databases are unchanged, the services are stopped. Use -To newest or an earlier time"
            }
        }
        if ([string]::CompareOrdinal($To, $until) -gt 0 -or [string]::CompareOrdinal($until, $now) -gt 0) {
            throw '-LostUntil must be between -To and now. The databases are unchanged, the services are stopped'
        }
        Write-Step "Restoring to $To"
        Invoke-ForEveryServer 'restore' {
            param($server)
            '--rm', '--no-deps', '-T', '-v', "${scratch}:/scratch", '-v', $key, '--entrypoint', "$scripts/restore-server.sh",
            $server.Service, '--identity', '/run/identity', '--lost-until', $until, '--to', $To
            if ($DiscardOld) { '--discard-old' }
            $more
        }
        Write-Step 'Emptying Redis and RabbitMQ, which speak of a time that is gone'
        Clear-Queues
        Start-Databases
        if (-not $WithoutLost) {
            Invoke-ForEveryServer 'start_lost' {
                param($server)
                '-d', '--no-deps', '-T', '--name', $server.Lost, '-v', "${scratch}:/scratch",
                '-e', "PGDATA=/scratch/lost-$($server.Name)", '-e', 'BACKUP_ENCRYPTION_RECIPIENT=', $server.Service
            }
        }
        Write-Step "Restored to $To. Next: recover.ps1 settle$onlyHint"
    }
    'rollback' {
        Write-Step 'Stopping the services'
        Remove-Lost
        Invoke-Docker compose stop
        Start-Databases
        Invoke-ForEveryServer 'rollback' {
            param($server)
            '--rm', '--no-deps', '-T', '-v', $key, '--entrypoint', "$scripts/rollback-server.sh",
            $server.Service, $server.Service, '--identity', '/run/identity'
        }
        Clear-Queues
        Write-Step 'Rolled back. Next, with the images of the earlier version: recover.ps1 settle'
    }
    'settle' {
        Write-Step 'Bringing the databases to the steps of this version'
        Invoke-ForEveryServer 'migrate' {
            param($server)
            '--rm', '--no-deps', '-T', '--entrypoint', "$scripts/migrate-restored.sh", $server.Service, $server.Service
        }
        $env:LOST_HOST_FORMAT = ''; $env:LOST_DATABASE_FORMAT = ''
        if (& docker ps -q --filter "name=^$($servers[0].Lost)`$") {
            $env:LOST_HOST_FORMAT = "$project-{}-lost"
            foreach ($server in $servers) {
                $tries = 0
                while ($true) {
                    & docker exec $server.Lost pg_isready -q -h 127.0.0.1
                    if ($LASTEXITCODE -eq 0) { break }
                    if (++$tries -ge 60) { throw "$($server.Lost) does not answer" }
                    Start-Sleep 1
                }
            }
        } elseif (Test-Rollback) {
            $env:LOST_DATABASE_FORMAT = '{}_before_rollback'
        } else {
            Write-Step 'There is no copy of the lost state, so everything unclear is held back'
        }
        Invoke-Recovery settle
        Write-Step "Settled. Read `"todo`" above. Next: recover.ps1 release$onlyHint"
    }
    'release' {
        $env:LOST_HOST_FORMAT = ''; $env:LOST_DATABASE_FORMAT = ''
        Invoke-Recovery check
        Invoke-Recovery release
        Remove-Lost
        & docker volume inspect $scratch 2>$null | Out-Null
        if ($LASTEXITCODE -eq 0) {
            foreach ($server in $servers) {
                Invoke-Once -v "${scratch}:/scratch" --entrypoint rm $server.Service -rf "/scratch/lost-$($server.Name)"
            }
        }
        Write-Step 'Released. Next: docker compose up -d --wait'
        Write-Step 'The old files hold personal data: recover.ps1 clean within 30 days'
    }
    'clean' {
        Remove-Lost
        foreach ($server in $servers) {
            Invoke-Once --entrypoint sh $server.Service -c "echo `"DROP DATABASE IF EXISTS \`"`${POSTGRES_DB}_before_rollback\`" WITH (FORCE)`" | PGPASSWORD=`$POSTGRES_PASSWORD psql -X -q -v ON_ERROR_STOP=1 -h $($server.Service) -U `$POSTGRES_USER -d postgres"
        }
        & docker volume inspect $scratch 2>$null | Out-Null
        if ($LASTEXITCODE -eq 0) { Invoke-Docker volume rm $scratch | Out-Null }
        Write-Step 'The copies of the old databases are gone'
    }
}
