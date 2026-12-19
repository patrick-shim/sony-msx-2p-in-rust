# Compiles the actual Pascal helpers and exits InitializeSetup before any wizard
# or install write. No desktop interaction and no real app registration occur.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$BuildRoot,
    [Parameter(Mandatory)][string]$InnoCompiler
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'Invoke-LoggedNative.ps1')
$root = (Resolve-Path -LiteralPath $BuildRoot).Path
$tempPrefix = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
if (-not $root.StartsWith($tempPrefix, [StringComparison]::OrdinalIgnoreCase) -or
    -not (Test-Path -LiteralPath (Join-Path $root 'OWNER.txt') -PathType Leaf)) {
    throw 'Use an owned temporary BuildRoot with OWNER.txt.'
}
$ancestor = $root
while ($ancestor) {
    if ((Get-Item -LiteralPath $ancestor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw 'Test BuildRoot must have no reparse ancestors.'
    }
    $ancestor = [IO.Path]::GetDirectoryName($ancestor)
}
$run = Join-Path $root ('setup-selftest-' + [Guid]::NewGuid().ToString('N'))
$fixtures = Join-Path $run 'fixtures'
$payload = Join-Path $run 'payload'
$output = Join-Path $run 'output'
$temporary = Join-Path $run 'os-temp'
$portable = Join-Path $fixtures 'portable'
$null = New-Item -ItemType Directory -Path @(
    (Join-Path $portable 'local/saves'), (Join-Path $portable 'roms'), (Join-Path $portable 'disks'),
    (Join-Path $portable 'dist'), (Join-Path $fixtures 'plain'),
    (Join-Path $fixtures 'sony-msx-hbf1xv-codex'), (Join-Path $fixtures 'cmake-reference/src'),
    (Join-Path $fixtures 'normal'), (Join-Path $payload 'assets'), (Join-Path $payload 'notices'),
    $output, $temporary
) -Force
foreach ($file in @(
    (Join-Path $portable 'Cargo.toml'), (Join-Path $fixtures 'cmake-reference/CMakeLists.txt'),
    (Join-Path $fixtures 'cmake-reference/src/main.cpp'), (Join-Path $payload 'MSX Studio.exe'),
    (Join-Path $payload 'assets/fixture.txt'), (Join-Path $payload 'notices/fixture.txt'),
    (Join-Path $payload 'NOTICES.txt'), (Join-Path $payload 'payload-manifest.json')
)) { [IO.File]::WriteAllText($file, 'Synthetic self-test; not an application.') }
$link = Join-Path $fixtures 'linked'
$null = New-Item -ItemType Junction -Path $link -Target (Join-Path $fixtures 'normal')
if ((Resolve-Path -LiteralPath (Join-Path $link '..')).Path -ne $fixtures) { throw 'Unexpected junction fixture parent.' }
$savedTemp = $env:TEMP
$savedTmp = $env:TMP
try {
    $env:TEMP = $temporary
    $env:TMP = $temporary
    $arguments = @(
        '--quiet-progress', '--no-ide-signtools', '--define=SetupSelfTest=1', '--define=PreviewOnly=1',
        ('--define=PayloadRoot=' + $payload), ('--define=PackageOutput=' + $output),
        '--define=AppVersion=0.4.3', (Join-Path $PSScriptRoot 'MSX-Studio.iss')
    )
    foreach ($platform in @('x64','arm64')) {
        Invoke-LoggedNative $InnoCompiler (@("--define=AppPlatform=$platform") + $arguments) (Join-Path $run "compile-$platform.log")
        if (-not (Test-Path -LiteralPath (Join-Path $output "MSX-Studio-0.4.3-windows-$platform-Setup.exe") -PathType Leaf)) {
            throw "Missing installer for $platform"
        }
    }
    $testLog = Join-Path $run 'preflight.log'
    $native = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString().ToLowerInvariant()
    Invoke-LoggedNative (Join-Path $output "MSX-Studio-0.4.3-windows-$native-Setup.exe") @(
        '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/SP-', ('/LOG=' + $testLog),
        ('/SELFTESTROOT=' + $fixtures), "/UPDATEPID=$PID"
    ) (Join-Path $run 'run.log') @(1)
    $log = [IO.File]::ReadAllText($testLog)
    if ($log -notmatch 'MSX_SETUP_SELFTEST_PASS: 23 assertions' -or $log -match 'MSX_SETUP_SELFTEST_FAIL') {
        throw "Pascal setup preflight failed. Inspect $testLog"
    }
    if (Test-Path -LiteralPath (Join-Path $run 'program')) { throw 'Self-test created a program directory.' }
    Write-Output ('Pascal setup preflight: 23 assertions passed. No wizard/install. Log: ' + $testLog)
}
finally {
    $env:TEMP = $savedTemp
    $env:TMP = $savedTmp
    # Staging/logs stay in the caller-owned build tree for review and its central
    # cleanup. Detach the junction so later cleanup never traverses a link.
    if (Test-Path -LiteralPath $link) { [IO.Directory]::Delete($link) }
}
