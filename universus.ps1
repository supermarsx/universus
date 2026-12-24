# Starts the command that installs, updates and manages the game: .\universus.ps1 help
#
# The program is built from crates/universus-cli the first time, in a small container,
# and kept in .deploy.local\bin. No Rust is needed on this machine, and nothing ready-made
# is downloaded. UNIVERSUS_PROGRAM names a program that you built yourself.
# On Linux and macOS use ./universus.
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
if (-not $env:UNIVERSUS_ROOT) { $env:UNIVERSUS_ROOT = $root }

function Stop-Start([string]$What, [string]$Next, [int]$Code = 1) {
    [Console]::Error.WriteLine("ERROR  $What")
    [Console]::Error.WriteLine("Next:  $Next")
    exit $Code
}

if ($env:UNIVERSUS_PROGRAM) {
    & $env:UNIVERSUS_PROGRAM @args
    exit $LASTEXITCODE
}
if ($PSVersionTable.PSVersion.Major -ge 6 -and -not $IsWindows) {
    & sh (Join-Path $root 'universus') @args
    exit $LASTEXITCODE
}

# The program is another one as soon as a file of its source is.
$crate = Join-Path $root 'crates\universus-cli'
$files = @(Get-Item (Join-Path $crate 'Cargo.toml')) + @(Get-ChildItem (Join-Path $crate 'src') -Filter '*.rs' | Sort-Object Name)
$hashes = ($files | ForEach-Object { (Get-FileHash -Algorithm SHA256 -LiteralPath $_.FullName).Hash }) -join ''
$sha = [System.Security.Cryptography.SHA256]::Create()
$source = -join ($sha.ComputeHash([System.Text.Encoding]::ASCII.GetBytes($hashes))[0..7] | ForEach-Object { $_.ToString('x2') })
$bin = Join-Path $root '.deploy.local\bin'
$program = Join-Path $bin "universus-ps-$source.exe"

if (-not (Test-Path -LiteralPath $program)) {
    $engine = 'docker', 'podman' | Where-Object { Get-Command $_ -CommandType Application -ErrorAction SilentlyContinue } | Select-Object -First 1
    if (-not $engine) { Stop-Start 'neither Docker nor Podman is installed' 'Install one of them, or build the command with cargo and set UNIVERSUS_PROGRAM' 5 }
    $ErrorActionPreference = 'Continue'
    & $engine info *> $null
    if ($LASTEXITCODE -ne 0) { Stop-Start "$engine does not answer" 'Start it, and wait until it is ready' 5 }
    [Console]::Error.WriteLine('== Building the command universus in a container, once. This takes some minutes')
    $null = New-Item -ItemType Directory -Force -Path $bin
    $tag = "universus-command:$source"
    $name = "universus-command-$PID"
    & $engine build -q -f (Join-Path $crate 'Dockerfile') --build-arg 'TARGET=x86_64-pc-windows-gnu' -t $tag $root | Out-Null
    if ($LASTEXITCODE -ne 0) { Stop-Start 'the command could not be built, see above' 'Is there a connection to the internet? The first build needs one' }
    # Copied, because Windows PowerShell changes bytes in a pipe.
    $new = Join-Path $bin "new-$PID.exe"
    & $engine create --name $name $tag | Out-Null
    & $engine cp "${name}:/universus" $new | Out-Null
    & $engine rm $name | Out-Null
    & $engine image rm $tag *> $null
    if (Test-Path -LiteralPath $new) { & $new version *> $null } else { $global:LASTEXITCODE = 1 }
    if ($LASTEXITCODE -ne 0) { Stop-Start 'the command was built but does not start on this machine' 'Build it with cargo, and set UNIVERSUS_PROGRAM' }
    Move-Item -Force -LiteralPath $new -Destination $program
    # One that still runs, during an update, stays until the next time.
    Get-ChildItem $bin -Filter 'universus-ps-*.exe' | Where-Object { $_.FullName -ne $program } | Remove-Item -Force -ErrorAction SilentlyContinue
}
& $program @args
exit $LASTEXITCODE
