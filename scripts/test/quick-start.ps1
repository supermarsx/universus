# No downloads or game processes. Run with both powershell.exe and pwsh.exe.
$ErrorActionPreference = 'Stop'
$script = (Resolve-Path (Join-Path $PSScriptRoot '..\quick-start.ps1')).ProviderPath
$scratch = Join-Path ([IO.Path]::GetTempPath()) ('universus fixture ' + [guid]::NewGuid().ToString('N'))
$native = [Environment]::GetEnvironmentVariable('PROCESSOR_ARCHITECTURE', 'Machine')
$arch = if ($native -eq 'ARM64') { 'arm64' } else { 'x64' }
$env:UNIVERSUS_TAG = $env:UNIVERSUS_MODE = $env:UNIVERSUS_PORT = $env:UNIVERSUS_WORLD = $null
$env:UNIVERSUS_PROJECT = $env:UNIVERSUS_SITE = $env:UNIVERSUS_IMAGE_SOURCE = $null
$env:UNIVERSUS_HOME = Join-Path $scratch 'My colony'
function Assert-UniversusFailure($Action, $Expected) {
    try { & $Action } catch {
        if ($_.Exception.Message -like "*$Expected*") { return }
        throw
    }
    throw "Expected $Expected"
}
try {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $stem = "universus-v0.0.0+build.123-windows-$arch"
    $package = Join-Path $scratch $stem
    [void][IO.Directory]::CreateDirectory($package)
    foreach ($name in 'universus-local.exe','universus.exe','license.md','standalone.md','ignore.dll') {
        [IO.File]::WriteAllText((Join-Path $package $name), 'fixture')
    }
    $file = Join-Path $scratch "$stem.zip"
    $checksum = Join-Path $scratch "$stem.sha256"
    [IO.Compression.ZipFile]::CreateFromDirectory($package, $file, [IO.Compression.CompressionLevel]::Fastest, $true)
    $sum = (Get-FileHash -LiteralPath $file).Hash.ToLowerInvariant() + "  $stem.zip"
    $params = @{ Archive=$file; ChecksumFile=$checksum; Yes=$true; DownloadOnly=$true }
    $expected = Join-Path $env:UNIVERSUS_HOME "bin\$stem\universus-local.exe"
    [IO.File]::WriteAllText($checksum, ('0' * 64) + "  $stem.zip")
    Assert-UniversusFailure { & $script @params } 'mismatch'
    [IO.File]::WriteAllLines($checksum, [string[]]@($sum, $sum))
    Assert-UniversusFailure { & $script @params } 'exactly one'
    if (Test-Path -LiteralPath $expected) { throw 'Installed unverified package.' }
    [IO.File]::WriteAllLines($checksum, [string[]]@("$sum.other", $sum))
    foreach ($attempt in 1,2) {
        $result = & $script @params
        if ($result -ne $expected -or [IO.File]::ReadAllText($expected) -ne 'fixture') { throw 'Failed verified install.' }
    }
    if (Test-Path -LiteralPath (Join-Path (Split-Path $expected) 'ignore.dll')) { throw 'Unexpected extraction.' }
    [IO.File]::WriteAllText($expected, 'changed')
    Assert-UniversusFailure { & $script @params } 'differs'
    Assert-UniversusFailure { & $script @params -World '..' } 'world name'
    Assert-UniversusFailure { & $script @params -Port 65536 } 'port'
    Assert-UniversusFailure { & $script @params -Tag 'v1/evil' } 'tag'
    if ([IO.File]::ReadAllText($expected) -ne 'changed') { throw 'Overwrote local file.' }
    Assert-UniversusFailure { & $script -Mode docker -Yes } 'ConfirmDeploy'
    # Exercise the real preview selector with a local outer artifact and mock gh.
    & {
        $ast = [scriptblock]::Create((Get-Content -Raw -LiteralPath $script)).Ast
        $selector = $ast.Find({ param($node)
            $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Save-UniversusPreview'
        }, $true)
        Set-Item Function:Save-UniversusPreview -Value $selector.Body.GetScriptBlock()
        $repo = 'supermarsx/universus'
        $web = "https://github.com/$repo"
        $LASTEXITCODE = 0
        $content = Join-Path $scratch 'content'
        $out = Join-Path $scratch 'preview'
        [void][IO.Directory]::CreateDirectory($content)
        [void][IO.Directory]::CreateDirectory($out)
        [IO.File]::Copy($file, (Join-Path $content "$stem.zip"))
        [IO.File]::Copy($checksum, (Join-Path $content "$stem.sha256"))
        $fixture = Join-Path $scratch 'artifact.zip'
        [IO.Compression.ZipFile]::CreateFromDirectory($content, $fixture)
        function Get-UniversusTool { return 'Invoke-PreviewFixture' }
        function Invoke-PreviewFixture {
            $cmd = $args -join ' '
            if ($cmd -like "run list --repo github.com/$repo --workflow release.yml --branch main --event push --status success --limit 1 *") {
                return '[{"databaseId":400,"number":123,"headSha":"fixture"}]'
            }
            if ($cmd -ne "api --hostname github.com repos/$repo/actions/runs/400/artifacts") { throw "Unexpected gh invocation $cmd" }
            return @{artifacts=@(@{id=600;name="universus-windows-$arch";expired=$false;digest="sha256:$hash"})} | ConvertTo-Json -Depth 4
        }
        function Save-UniversusArtifact($Executable, $ArtifactId, $OutputPath) {
            if ($ArtifactId -ne 600) { throw 'Unexpected artifact ID' }
            [IO.File]::Copy($fixture, $OutputPath, $true)
        }
        $hash = '0' * 64
        Assert-UniversusFailure { Save-UniversusPreview $out $arch } 'artifact SHA256 mismatch'
        $hash = (Get-FileHash -LiteralPath $fixture).Hash
        $zip, $manifest = Save-UniversusPreview $out $arch
        if ((Get-FileHash -LiteralPath $zip).Hash -ne (Get-FileHash -LiteralPath $file).Hash -or
            (Get-FileHash -LiteralPath $manifest).Hash -ne (Get-FileHash -LiteralPath $checksum).Hash) { throw 'Incorrect preview files.' }
    }
    # Mirror the public release layout and never reach GitHub.
    $release = "universus-v1.2.3-windows-$arch"
    $stable = Join-Path $scratch $release
    [IO.Directory]::Move($package, $stable)
    [IO.Compression.ZipFile]::CreateFromDirectory($stable, "$stable.zip", [IO.Compression.CompressionLevel]::Fastest, $true)
    $stableSum = (Get-FileHash -LiteralPath "$stable.zip").Hash
    function Invoke-RestMethod { return @{tag_name='v1.2.3'} }
    function Invoke-WebRequest {
        param($Uri,$OutFile,[switch]$UseBasicParsing,$TimeoutSec)
        $prefix = 'https://github.com/supermarsx/universus/releases/download/v1.2.3'
        if ($Uri -eq "$prefix/SHA256SUMS") { [IO.File]::WriteAllText($OutFile, "$stableSum  $release.zip") }
        elseif ($Uri -eq "$prefix/$release.zip") { [IO.File]::Copy("$stable.zip",$OutFile) }
        else { throw "Unexpected URL $Uri" }
    }
    $program = & $script -Mode release -Yes -DownloadOnly
    if ($program -ne (Join-Path $env:UNIVERSUS_HOME "bin\$release\universus-local.exe")) { throw 'Release path mismatch.' }
    function Invoke-RestMethod {
        $failure = New-Object System.Exception('Not found')
        Add-Member -InputObject $failure -NotePropertyName Response -NotePropertyValue @{StatusCode=404}
        throw $failure
    }
    Assert-UniversusFailure { & $script -Mode release -Yes -DownloadOnly } 'explicitly'
    $program = & $script -Mode release -Tag v1.2.3 -Yes -DownloadOnly
    if (!(Test-Path -LiteralPath $program)) { throw 'Tag did not bypass latest release lookup.' }
    function Read-Host { param($Prompt) if ($Prompt -match 'Y/n') { return 'n' }; return '' }
    function Invoke-RestMethod { throw 'Unexpected network request' }
    Get-Content -Raw -LiteralPath $script | Invoke-Expression
    if (Test-Path -LiteralPath (Join-Path $env:UNIVERSUS_HOME 'alpha')) { throw 'Created a save.' }
    Write-Host "Passed PowerShell $($PSVersionTable.PSVersion)"
} finally {
    if ((Resolve-Path -LiteralPath $scratch).ProviderPath -eq $scratch) {
        Remove-Item -LiteralPath $scratch -Recurse -Force
    }
}
