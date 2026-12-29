# Windows PowerShell 5.1 and PowerShell 7 on Windows. Run as an ordinary user.
# irm https://raw.githubusercontent.com/supermarsx/universus/main/scripts/quick-start.ps1 | iex
# Offline: .\quick-start.ps1 -Archive FILE.zip -ChecksumFile SHA256SUMS -Yes -DownloadOnly
param(
    [string]$Mode = $env:UNIVERSUS_MODE,
    [string]$Tag = $env:UNIVERSUS_TAG,
    [string]$World = $env:UNIVERSUS_WORLD,
    [string]$Port = $env:UNIVERSUS_PORT,
    [string]$InstallRoot = $env:UNIVERSUS_HOME,
    [string]$Archive, [string]$ChecksumFile,
    [switch]$Yes, [switch]$DownloadOnly, [switch]$ConfirmDeploy
)

# Limit functions and preference changes to this invocation, including under iex.
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    $repo = 'supermarsx/universus'
    $web = "https://github.com/$repo"
    $api = "https://api.github.com/repos/$repo"
    if ($env:OS -ne 'Windows_NT') { throw 'On Linux or macOS run scripts/quick-start.sh instead.' }

    function Read-UniversusChoice($Question, $Default) {
        if ($Yes) { return $Default }
        $reply = (Read-Host "$Question [$Default]").Trim()
        if ($reply) { return $reply }
        return $Default
    }
    function Confirm-UniversusStart($Question) {
        return (Read-UniversusChoice "$Question (Y/n)" 'Y') -match '^(y|yes)$'
    }
    function Get-UniversusTool($Name) {
        $tool = Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if (!$tool) { throw "Install $Name and restart PowerShell before continuing." }
        return $tool.Source
    }
    function Get-UniversusArchitecture {
        $machine = [Environment]::GetEnvironmentVariable('PROCESSOR_ARCHITECTURE', 'Machine')
        if (!$machine) { $machine = $env:PROCESSOR_ARCHITEW6432 }
        if (!$machine) { $machine = $env:PROCESSOR_ARCHITECTURE }
        switch ($machine) {
            'AMD64' { return 'x64' }
            'ARM64' { return 'arm64' }
            default { throw "Unsupported architecture $machine. Use Windows on x64 or ARM64." }
        }
    }
    function Save-UniversusArtifact($Executable, $ArtifactId, $OutputPath) {
        # Windows PowerShell corrupts raw ZIP bytes in pipelines and redirections.
        $download = New-Object System.Diagnostics.Process
        $download.StartInfo.FileName = $Executable
        $download.StartInfo.Arguments = "api --hostname github.com repos/$repo/actions/artifacts/$ArtifactId/zip"
        $download.StartInfo.UseShellExecute = $false
        $download.StartInfo.RedirectStandardOutput = $true
        $stream = [IO.File]::Create($OutputPath)
        try {
            [void]$download.Start()
            $download.StandardOutput.BaseStream.CopyTo($stream)
            $download.WaitForExit()
            if ($download.ExitCode) { throw 'Preview download failed.' }
        } finally { $stream.Dispose(); $download.Dispose() }
    }
    function Save-UniversusPreview {
        param($Directory, $Arch)
        $gh = Get-UniversusTool 'gh.exe'
        $project = "github.com/$repo"
        $runs = & $gh run list --repo $project --workflow release.yml --branch main --event push --status success --limit 1 --json databaseId,number,headSha
        if ($LASTEXITCODE) { throw 'Cannot list builds. Sign in with gh auth login --hostname github.com and retry.' }
        $run = ($runs | ConvertFrom-Json | Select-Object -First 1)
        if (!$run -or $run.databaseId -notmatch '^[1-9][0-9]*$' -or $run.number -notmatch '^[1-9][0-9]*$') {
            throw 'No successful main Release binaries build was found.'
        }
        Write-Host "Preview from main commit $($run.headSha) - $web/actions/runs/$($run.databaseId)"
        $json = & $gh api --hostname github.com "repos/$repo/actions/runs/$($run.databaseId)/artifacts"
        if ($LASTEXITCODE) { throw 'Unable to list preview artifacts.' }
        $found = @(($json | ConvertFrom-Json).artifacts | Where-Object { !$_.expired -and $_.name -ceq "universus-windows-$Arch" })
        if ($found.Count -ne 1 -or $found[0].id -notmatch '^[1-9][0-9]*$' -or $found[0].digest -notmatch '^sha256:[a-f0-9]{64}$') {
            throw 'No unique, unexpired preview with a SHA256 digest. Artifacts expire after 14 days. Try source mode.'
        }
        $outer = Join-Path $Directory 'artifact.zip'
        Save-UniversusArtifact $gh $found[0].id $outer
        if ((Get-FileHash -LiteralPath $outer).Hash -ne $found[0].digest.Substring(7)) { throw 'GitHub artifact SHA256 mismatch.' }
        $stem = "universus-v0.0.0+build.$($run.number)-windows-$Arch"
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $artifact = [IO.Compression.ZipFile]::OpenRead($outer)
        try {
            foreach ($name in "$stem.zip", "$stem.sha256") {
                $entry = @($artifact.Entries | Where-Object { $_.FullName -ceq $name })
                if ($entry.Count -ne 1) { throw "Expected one $name in preview." }
                [IO.Compression.ZipFileExtensions]::ExtractToFile($entry[0], (Join-Path $Directory $name))
            }
        } finally { $artifact.Dispose() }
        return (Join-Path $Directory "$stem.zip"), (Join-Path $Directory "$stem.sha256")
    }
    function Install-UniversusPackage($Zip, $Manifest, $Arch, $Directory) {
        $leaf = [IO.Path]::GetFileName($Zip)
        if ($leaf -cnotmatch "^universus-v[0-9]+\.[0-9]+\.[0-9]+(\+build\.[0-9]+)?-windows-$Arch\.zip\z") {
            throw "Expected a Universus Windows $Arch archive with its original filename."
        }
        $stem = [IO.Path]::GetFileNameWithoutExtension($leaf)
        $pattern = '^([0-9a-fA-F]{64}) [ *]' + [regex]::Escape($leaf) + '$'
        $sums = @(Get-Content -LiteralPath $Manifest | Where-Object { $_ -cmatch $pattern })
        if ($sums.Count -ne 1) { throw "Expected exactly one SHA256 entry for $leaf." }
        $actual = (Get-FileHash -LiteralPath $Zip -Algorithm SHA256).Hash
        if ($actual -ne $sums[0].Substring(0, 64)) { throw "SHA256 mismatch for $leaf. Nothing will run." }
        Write-Host "Verified $leaf"
        $destination = Join-Path $InstallRoot "bin\$stem"
        $staging = Join-Path $Directory 'verified'
        [void][IO.Directory]::CreateDirectory($staging)
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $bundle = [IO.Compression.ZipFile]::OpenRead($Zip)
        try {
            # Explicit paths only. Never unpack arbitrary paths or additional executables.
            foreach ($file in 'universus-local.exe','universus.exe','license.md','standalone.md') {
                $entry = @($bundle.Entries | Where-Object { $_.FullName.Replace('\','/') -ceq "$stem/$file" })
                if ($entry.Count -ne 1 -or !$entry[0].Length) { throw "Missing or duplicate package file $file." }
                $newFile = Join-Path $staging $file
                [IO.Compression.ZipFileExtensions]::ExtractToFile($entry[0], $newFile)
                if (Test-Path -LiteralPath $destination) {
                    $installed = Join-Path $destination $file
                    if ((Get-FileHash -LiteralPath $installed).Hash -ne (Get-FileHash -LiteralPath $newFile).Hash) {
                        throw "Existing package differs at $installed. Choose a new UNIVERSUS_HOME."
                    }
                }
            }
        } finally { $bundle.Dispose() }
        if (!(Test-Path -LiteralPath $destination)) {
            [void][IO.Directory]::CreateDirectory((Split-Path -Parent $destination))
            [IO.Directory]::Move($staging, $destination)
        }
        return Join-Path $destination 'universus-local.exe'
    }
    function New-UniversusCheckout($Path) {
        $git = Get-UniversusTool 'git.exe'
        if ($env:GIT_DIR -or $env:GIT_WORK_TREE) { throw 'Start in a clean shell without GIT_DIR or GIT_WORK_TREE.' }
        if (Test-Path -LiteralPath $Path) { throw "Existing checkout left untouched at $Path. Resume from that folder or choose a different UNIVERSUS_HOME." }
        $ref = if ($Tag) { $Tag } else { 'main' }
        & $git clone --branch $ref --depth 1 -- "$web.git" $Path | Out-Host
        if ($LASTEXITCODE) { throw "Could not clone $ref." }
    }
    function Start-UniversusDocker {
        if ($DownloadOnly) { throw '-DownloadOnly applies only to solo modes.' }
        if ($env:UNIVERSUS_SITE -and $env:UNIVERSUS_SITE -ne 'local') { throw 'This Windows installer supports local Docker only.' }
        $project = if ($env:UNIVERSUS_PROJECT) { $env:UNIVERSUS_PROJECT } else { "universus-$($World.ToLowerInvariant())" }
        if ($project -cnotmatch '^[a-z0-9][a-z0-9_-]{0,47}\z') { throw 'Use a lowercase project name with letters, digits, underscores or hyphens.' }
        $images = if ($env:UNIVERSUS_IMAGE_SOURCE) { $env:UNIVERSUS_IMAGE_SOURCE } else { Read-UniversusChoice 'Pull prebuilt images (ghcr) or compile locally (build)' 'ghcr' }
        if ($images -cnotin 'ghcr','build') { throw 'Choose ghcr or build.' }
        $checkout = Join-Path $InstallRoot "docker\$project"
        Write-Host "Local multiplayer on localhost:$Port. Docker project $project ($images)."
        Write-Host "Checkout and local configuration in $checkout. Docker will create containers and persistent volumes."
        if ($Yes -and !$ConfirmDeploy) { throw 'Docker requires separate -ConfirmDeploy approval with -Yes.' }
        if (!$Yes -and (Read-Host 'Type DEPLOY to install and start this server') -cne 'DEPLOY') { return }
        $docker = Get-UniversusTool 'docker.exe'
        $endpoint = & $docker context inspect --format '{{.Endpoints.docker.Host}}'
        if ($LASTEXITCODE -or $endpoint -notmatch '^npipe://' -or ($env:DOCKER_HOST -and $env:DOCKER_HOST -notmatch '^npipe://')) {
            throw 'Use a local Docker Desktop context with Linux containers.'
        }
        $filter = "label=com.docker.compose.project=$project"
        foreach ($kind in 'container','volume','network') {
            $list = @($kind,'ls','-q','--filter',$filter)
            if ($kind -eq 'container') { $list += '--all' }
            $existing = & $docker @list
            if ($LASTEXITCODE -or $existing) { throw "Cannot confirm an unused Docker project. Check $project first." }
        }
        New-UniversusCheckout $checkout
        $engine = if ($PSVersionTable.PSVersion.Major -eq 5) { Join-Path $PSHOME 'powershell.exe' } else { Join-Path $PSHOME 'pwsh.exe' }
        $savedRoot = $env:UNIVERSUS_ROOT
        $savedProgram = $env:UNIVERSUS_PROGRAM
        Push-Location -LiteralPath $checkout
        try {
            $env:UNIVERSUS_ROOT = $checkout
            $env:UNIVERSUS_PROGRAM = $null
            foreach ($step in 'init','deploy','status') {
                $options = @($step)
                if ($step -eq 'init') { $options += '--site','local','--project',$project,'--engine','docker','--image-source',$images,'--web-port',$Port }
                if ($step -ne 'status') { $options += '--yes' }
                & $engine -NoProfile -File .\universus.ps1 @options
                if ($LASTEXITCODE) { throw "Universus $step failed. Inspect $checkout before retrying." }
            }
            Write-Host "Manage the server in $checkout with .\universus.ps1 status"
        } finally {
            $env:UNIVERSUS_ROOT = $savedRoot
            $env:UNIVERSUS_PROGRAM = $savedProgram
            Pop-Location
        }
    }

    Write-Host 'Universus | Quick Start for Windows'
    if (!$InstallRoot) { $InstallRoot = Join-Path $HOME 'Universus' }
    $InstallRoot = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($InstallRoot)
    if ($Archive -or $ChecksumFile) {
        if (!$Archive -or !$ChecksumFile -or ($Mode -and $Mode -ne 'release')) { throw 'Supply both -Archive and -ChecksumFile in release mode.' }
        $Mode = 'release'
    }
    if (!$Mode) {
        Write-Host '  1  Release   Solo, verified stable Windows download'
        Write-Host '  2  Preview   Solo, latest successful main build (requires signed-in gh)'
        Write-Host '  3  Source    Solo, build locally with Git and Rust'
        Write-Host '  4  Docker    Local multiplayer with Git and Docker Desktop'
        $Mode = Read-UniversusChoice 'Choose mode (1-4 or name)' '1'
    }
    $choices = @{'1'='release';'2'='preview';'3'='source';'4'='docker'}
    if ($choices[$Mode]) { $Mode = $choices[$Mode] }
    if ($Mode -notin 'release','preview','source','docker') { throw 'Choose release, preview, source or docker.' }
    if (!$World) {
        $World = if ($Mode -eq 'docker' -or $DownloadOnly) { 'alpha' } else { Read-UniversusChoice 'Solo world name (use the same name to resume)' 'alpha' }
    }
    if ($World -notmatch '^[a-z0-9][a-z0-9_-]{0,31}\z' -or $World -in 'source','bin','docker' -or $World -match '^(con|prn|aux|nul|com[0-9]|lpt[0-9])$') {
        throw 'Choose a world name of 1-32 letters, numbers, underscores or hyphens. Use alpha for the default.'
    }
    if ($Mode -eq 'release' -and !$Archive -and !$Tag) {
        $Tag = Read-UniversusChoice 'Release tag (vX.Y.Z) or latest' 'latest'
    }
    if ($Tag -eq 'latest') { $Tag = '' }
    if ($Tag -and $Tag -cnotmatch '^v[0-9]+\.[0-9]+\.[0-9]+\z') { throw 'Expected a release tag such as v1.2.3.' }
    if (!$Port) { $Port = if ($DownloadOnly) { '8787' } else { Read-UniversusChoice 'Local port' '8787' } }
    if ($Port -notmatch '^[1-9][0-9]{0,4}\z' -or [int]$Port -gt 65535) { throw 'Expected a port from 1 to 65535.' }
    if ($Mode -eq 'docker') { Start-UniversusDocker; return }
    $data = Join-Path $InstallRoot $World
    Write-Host "Solo save: $data. Existing saves resume automatically."
    Write-Host 'Solo play stays on this computer. Do not share or forward the port.'
    if (!$DownloadOnly -and !(Confirm-UniversusStart "Prepare the game and serve on http://127.0.0.1:$Port/")) { return }

    $arch = Get-UniversusArchitecture
    $oldProtocol = [Net.ServicePointManager]::SecurityProtocol
    try {
        if ($PSVersionTable.PSVersion.Major -eq 5) { [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 }
        if ($Mode -eq 'release' -and !$Archive -and !$Tag) {
            try {
                $latest = Invoke-RestMethod -Uri "$api/releases/latest" -UseBasicParsing -TimeoutSec 30
                $Tag = $latest.tag_name
                if (!$Tag -or $Tag -cnotmatch '^v[0-9]+\.[0-9]+\.[0-9]+\z') { throw 'Unexpected release tag.' }
            } catch {
                if ([int]$_.Exception.Response.StatusCode -ne 404) { throw }
                Write-Host 'No stable release yet. Preview requires signed-in GitHub CLI. Source requires Git and Rust.'
                if ($Yes) { throw 'Choose preview or source explicitly with UNIVERSUS_MODE.' }
                $Mode = Read-UniversusChoice 'Type preview or source, or press Enter to cancel' 'cancel'
                if ($Mode -notin 'preview','source') { return }
            }
        }
        if ($Mode -eq 'source') {
            $cargo = Get-UniversusTool 'cargo.exe'
            $checkout = Join-Path $InstallRoot 'source'
            New-UniversusCheckout $checkout
            $target = Join-Path $checkout 'target'
            Push-Location -LiteralPath $checkout
            $demo = $env:UNIVERSUS_EMBED_DEMO
            try {
                $env:UNIVERSUS_EMBED_DEMO = '0'
                & $cargo build --locked --release -p universus-local --target-dir $target
                if ($LASTEXITCODE) { throw "Build failed in $checkout." }
            } finally { $env:UNIVERSUS_EMBED_DEMO = $demo; Pop-Location }
            $program = Join-Path $target 'release\universus-local.exe'
        } else {
            if ($Mode -eq 'preview' -and $Tag) { throw 'Preview uses main. Remove UNIVERSUS_TAG.' }
            $scratch = Join-Path $InstallRoot ('.quick-start-' + [guid]::NewGuid().ToString('N'))
            [void][IO.Directory]::CreateDirectory($scratch)
            try {
                if ($Archive) {
                    $Archive = (Get-Item -LiteralPath $Archive).FullName
                    if ($Tag -and [IO.Path]::GetFileName($Archive) -cne "universus-$Tag-windows-$arch.zip") { throw 'Archive does not match the requested tag.' }
                } elseif ($Mode -eq 'preview') {
                    $Archive, $ChecksumFile = Save-UniversusPreview $scratch $arch
                } else {
                    $name = "universus-$Tag-windows-$arch.zip"
                    $Archive = Join-Path $scratch $name
                    $ChecksumFile = Join-Path $scratch 'SHA256SUMS'
                    $url = "$web/releases/download/$Tag"
                    Invoke-WebRequest -UseBasicParsing -Uri "$url/SHA256SUMS" -OutFile $ChecksumFile -TimeoutSec 60
                    Invoke-WebRequest -UseBasicParsing -Uri "$url/$name" -OutFile $Archive -TimeoutSec 600
                }
                $program = Install-UniversusPackage $Archive $ChecksumFile $arch $scratch
            } finally {
                $resolved = (Resolve-Path -LiteralPath $scratch).ProviderPath
                if ($resolved -eq $scratch -and (Split-Path -Parent $resolved) -eq $InstallRoot.TrimEnd('\')) {
                    Remove-Item -LiteralPath $resolved -Recurse -Force
                }
            }
        }
    } finally { [Net.ServicePointManager]::SecurityProtocol = $oldProtocol }
    if (!(Test-Path -LiteralPath $program -PathType Leaf)) { throw "Missing $program." }
    Write-Host "Program: $program"
    $safeProgram = $program.Replace("'", "''")
    $safeData = $data.Replace("'", "''")
    Write-Host "Start or resume: & '$safeProgram' serve --data '$safeData' --port $Port"
    if ($DownloadOnly) { return $program }
    Write-Host 'Wait for the game to print its address. Open that address in your browser. Press Ctrl+C here to stop.'
    & $program serve --data $data --port $Port
    if ($LASTEXITCODE) { throw 'Solo server stopped with an error. Check the message above before restarting.' }
}
