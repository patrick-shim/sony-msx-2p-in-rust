#Requires -Version 7.4
# Build both slices from one checkout, sign the combined app, then package it.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$OutputDirectory,
    [string]$AppIdentity,
    [string]$InstallerIdentity,
    [switch]$WithoutSoftwareDatabase
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-StrictMode -Version Latest
if (-not $IsMacOS) { throw 'macOS, Xcode command line tools and both Rust Darwin targets are required.' }
if ([bool]$AppIdentity -ne [bool]$InstallerIdentity) { throw 'Supply both Developer ID identities or neither.' }
. (Join-Path $PSScriptRoot '../Copy-ReleaseResources.ps1')

$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
$out = (Resolve-Path -LiteralPath $OutputDirectory).Path
$metadata = [IO.File]::ReadAllText((Join-Path $repo 'crates/msx-desktop/Cargo.toml'))
if ($metadata -notmatch '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"\s*$') { throw 'Missing desktop version.' }
$version = $Matches[1]
$name = "MSX-Studio-$version-macos-universal.pkg"
$destination = Join-Path $out $name
if (Test-Path -LiteralPath $destination) { throw "Refusing to replace $destination." }

$savedTarget = $env:CARGO_TARGET_DIR
$savedMinimum = $env:MACOSX_DEPLOYMENT_TARGET
# Reuse the native release objects built by this job's tests. Only accept the
# runner's direct target child, never a linked path, checkout, or shared cache.
$runnerTarget = $null
if ($env:GITHUB_ACTIONS -ceq 'true' -and $env:RUNNER_TEMP -and $savedTarget -and
    [IO.Path]::IsPathFullyQualified($env:RUNNER_TEMP) -and
    $savedTarget -ceq (Join-Path $env:RUNNER_TEMP 'target') -and
    (Test-Path -LiteralPath $savedTarget -PathType Container)) {
    $parent = Get-Item -LiteralPath $env:RUNNER_TEMP -Force
    $candidate = Get-Item -LiteralPath $savedTarget -Force
    if ($parent.LinkType -or $candidate.LinkType -or $candidate.Parent.FullName -cne $parent.FullName) {
        throw 'Refusing linked or redirected macOS runner target.'
    }
    $runnerTarget = $candidate.FullName
}
$run = [IO.Directory]::CreateTempSubdirectory('msx-mac-').FullName
$marker = Join-Path $run 'OWNER.txt'
$id = [Guid]::NewGuid().ToString('N')
[IO.File]::WriteAllText($marker, $id)
Push-Location -LiteralPath $repo
try {
    $env:CARGO_TARGET_DIR = $runnerTarget ?? (Join-Path $run 'target')
    $env:MACOSX_DEPLOYMENT_TARGET = '11.0'
    $root = Join-Path $run 'payload'
    $app = Join-Path $root 'MSX Studio.app'
    $resources = Join-Path $app 'Contents/Resources'
    $bin = Join-Path $app 'Contents/MacOS'
    $null = New-Item -ItemType Directory -Path $resources, $bin
    $template = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'Info.plist'))
    $info = Join-Path $app 'Contents/Info.plist'
    [IO.File]::WriteAllText($info, $template.Replace('@VERSION@', $version))
    & /usr/bin/plutil -lint $info
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'msx-studio.icns') -Destination $resources
    $files = @(Copy-ReleaseResources -Payload $resources -Run $run -WithoutSoftwareDatabase:$WithoutSoftwareDatabase)
    [ordered]@{Product='MSX Studio'; Version=$version; Files=$files} |
        ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $resources 'payload-manifest.json')

    $slices = @()
    foreach ($target in @('aarch64-apple-darwin', 'x86_64-apple-darwin')) {
        & cargo build --release --locked --offline --target $target -p msx-desktop --bin sony-msx-desktop
        $slices += Join-Path $env:CARGO_TARGET_DIR "$target/release/sony-msx-desktop"
    }
    $exe = Join-Path $bin 'MSX Studio'
    & /usr/bin/lipo -create @slices -output $exe
    & /usr/bin/lipo $exe -verify_arch arm64 x86_64
    & /bin/chmod 755 $exe
    $signInstaller = @()
    if ($AppIdentity) {
        & /usr/bin/codesign --force --timestamp --options runtime --sign $AppIdentity $app
        $signInstaller = @('--sign', $InstallerIdentity, '--timestamp')
    } else {
        & /usr/bin/codesign --force --sign '-' $app
    }
    & /usr/bin/codesign --verify --strict --all-architectures $app

    # Keep upgrades tied to /Applications, even when another copy exists.
    $components = Join-Path $run 'components.plist'
    & /usr/bin/pkgbuild --analyze --root $root $components
    & /usr/libexec/PlistBuddy -c 'Set :0:BundleIsRelocatable false' $components
    $staged = Join-Path $run $name
    & /usr/bin/pkgbuild --root $root --component-plist $components --install-location /Applications `
        --identifier io.github.patrick-shim.msx-studio.pkg --version $version @signInstaller $staged
    if ($InstallerIdentity) { & /usr/sbin/pkgutil --check-signature $staged }
    $paths = & /usr/sbin/pkgutil --payload-files $staged
    foreach ($file in $files) {
        if ($paths -cnotcontains "./MSX Studio.app/Contents/Resources/$($file.Path)" -and
            $paths -cnotcontains "MSX Studio.app/Contents/Resources/$($file.Path)") {
            throw "Package omitted $($file.Path)"
        }
    }
    [IO.File]::Copy($staged, $destination, $false)
    Get-FileHash -LiteralPath $destination -Algorithm SHA256
} finally {
    Pop-Location
    $env:CARGO_TARGET_DIR = $savedTarget
    $env:MACOSX_DEPLOYMENT_TARGET = $savedMinimum
    $path = (Resolve-Path -LiteralPath $run).Path
    if ($path -cne $run -or [IO.Path]::GetDirectoryName($path) -cne [IO.Path]::GetTempPath().TrimEnd('/') -or
        (Get-Item -LiteralPath $run -Force).LinkType -or [IO.File]::ReadAllText($marker) -cne $id) {
        throw "Build staging ownership changed, refusing cleanup of $run"
    }
    Remove-Item -LiteralPath $path -Recurse -Force
}
