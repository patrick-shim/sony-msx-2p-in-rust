[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$BuildRoot,
    [Parameter(Mandatory)][string]$InnoCompiler,
    [ValidateSet('x64','arm64')][string]$Architecture = 'x64',
    [switch]$SkipBuild,
    [switch]$WithoutSoftwareDatabase,
    [switch]$PreviewOnly,
    [switch]$RequireSigned
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'Inspect-Pe.ps1')
. (Join-Path $PSScriptRoot 'Invoke-LoggedNative.ps1')
. (Join-Path $PSScriptRoot 'Get-SourceFingerprint.ps1')
. (Join-Path $PSScriptRoot '../Copy-ReleaseResources.ps1')
. (Join-Path $PSScriptRoot '../Get-RunnerTarget.ps1')

$Architecture = $Architecture.ToLowerInvariant()
$target = if ($Architecture -eq 'arm64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
$flagsName = 'CARGO_TARGET_' + $target.Replace('-','_').ToUpperInvariant() + '_RUSTFLAGS'
$workspace = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
$buildRootPath = [IO.Path]::GetFullPath($BuildRoot)
$tempPrefix = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
if (-not $buildRootPath.StartsWith($tempPrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'BuildRoot must be an owned directory inside the current user temporary directory.'
}
$ancestor = $buildRootPath
while ($ancestor) {
    $item = Get-Item -LiteralPath $ancestor -Force
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw 'BuildRoot and its ancestors must not be junctions or symbolic links.'
    }
    $ancestor = [IO.Path]::GetDirectoryName($ancestor)
}
if (-not (Test-Path -LiteralPath (Join-Path $buildRootPath 'OWNER.txt') -PathType Leaf)) {
    throw 'BuildRoot must already contain an OWNER.txt identifying this build workspace.'
}
$compiler = (Resolve-Path -LiteralPath $InnoCompiler).Path
$signature = Get-AuthenticodeSignature -LiteralPath $compiler
if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'Pyrsys B\.V\.') {
    throw 'Use the verified official Inno Setup compiler, signed by Pyrsys B.V.'
}
$compilerBanner = (& $compiler '--version' 2>&1 | Out-String)
if ($compilerBanner.Trim() -ne '7.1.1') {
    throw 'This package is maintained against the official Inno Setup 7.1.1 compiler.'
}
$manifest = Get-Content -LiteralPath (Join-Path $workspace 'crates/msx-desktop/Cargo.toml') -Raw
$versionMatch = [regex]::Match($manifest, '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"\s*$')
if (-not $versionMatch.Success) { throw 'Cannot read the desktop package version.' }
$version = $versionMatch.Groups[1].Value
$sourceFingerprint = Get-SourceFingerprint $workspace
$run = Join-Path $buildRootPath ('package-' + [DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss') + '-' + [Guid]::NewGuid().ToString('N'))
$payload = Join-Path $run 'payload'
$output = Join-Path $run 'output'
$null = New-Item -ItemType Directory -Path $payload, $output
[IO.File]::WriteAllText((Join-Path $run 'OWNER.txt'), 'MSX Studio packaging staging. No user data. ' + $workspace)

$savedTarget = $env:CARGO_TARGET_DIR
$savedTargetFlags = [Environment]::GetEnvironmentVariable($flagsName)
$savedRustFlags = $env:RUSTFLAGS
$savedEncodedFlags = $env:CARGO_ENCODED_RUSTFLAGS
$previousLocation = Get-Location
try {
    Set-Location -LiteralPath $workspace
    $env:CARGO_TARGET_DIR = (Get-RunnerTarget) ?? (Join-Path $buildRootPath 'target')
    # Explicit --target isolates this flag from host build scripts and proc macros.
    [Environment]::SetEnvironmentVariable($flagsName, '-C target-feature=+crt-static')
    $env:RUSTFLAGS = $null
    $env:CARGO_ENCODED_RUSTFLAGS = $null
    $executable = Join-Path $env:CARGO_TARGET_DIR "$target/release/sony-msx-desktop.exe"
    $buildRecord = Join-Path $env:CARGO_TARGET_DIR "$target/release/msx-build-inputs.json"
    if (-not $SkipBuild) {
        Invoke-LoggedNative (Get-Command cargo -CommandType Application).Source @(
            'build', '--release', '--locked', '--offline', '--target', $target,
            '-p', 'msx-desktop', '--bin', 'sony-msx-desktop'
        ) (Join-Path $run 'cargo-build.log')
        if ((Get-SourceFingerprint $workspace) -ne $sourceFingerprint) { throw 'Source changed during the release build; rebuild from frozen inputs.' }
        [ordered]@{SourceFingerprint=$sourceFingerprint;Version=$version;Target=$target;StaticCRT=$true;BinarySHA256=(Get-FileHash -LiteralPath $executable -Algorithm SHA256).Hash} |
            ConvertTo-Json | Set-Content -LiteralPath $buildRecord -Encoding UTF8
    }
    else {
        if (-not (Test-Path -LiteralPath $buildRecord -PathType Leaf)) { throw 'SkipBuild requires a build-package source record; run one normal build first.' }
        $record = ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($buildRecord))
        if ($record.SourceFingerprint -ne $sourceFingerprint -or $record.Version -ne $version -or $record.Target -ne $target -or -not $record.StaticCRT -or
            $record.BinarySHA256 -ne (Get-FileHash -LiteralPath $executable -Algorithm SHA256).Hash) {
            throw 'SkipBuild source/configuration record is stale; rebuild the current inputs.'
        }
    }
    if (-not (Test-Path -LiteralPath $executable -PathType Leaf)) {
        throw 'The explicit-target release executable does not exist.'
    }
    $pe = Get-PeMetadata -Path $executable -Architecture $Architecture
    $crtImports = @($pe.Imports | Where-Object { $_ -match '^(vcruntime|msvcp|concrt|vcomp|ucrtbase|api-ms-win-crt)' })
    if ($crtImports.Count -ne 0) { throw ('Non-static C runtime imports: ' + ($crtImports -join ', ')) }
    foreach ($resource in @(3, 14, 16)) {
        if ($resource -notin $pe.ResourceIds) { throw "Missing PE icon/version resource $resource" }
    }
    if ($pe.Version.ProductVersion -ne $version -or $pe.Version.FileDescription -ne 'MSX Studio') {
        throw 'Executable version resources do not match the source package.'
    }
    $appSignature = Get-AuthenticodeSignature -LiteralPath $executable
    if ($RequireSigned -and $appSignature.Status -ne 'Valid') { throw 'RequireSigned: application does not have a valid trusted Authenticode signature.' }
    $pe | Select-Object Imports, ResourceIds, @{Name='ProductVersion';Expression={$_.Version.ProductVersion}} |
        ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $run 'pe-inspection.json') -Encoding UTF8

    $entries = @(Copy-ReleaseResources -Payload $payload -Run $run -WithoutSoftwareDatabase:$WithoutSoftwareDatabase)
    $stagedExe = Join-Path $payload 'MSX Studio.exe'
    Copy-Item -LiteralPath $executable -Destination $stagedExe
    $hash = (Get-FileHash -LiteralPath $executable -Algorithm SHA256).Hash
    if ((Get-FileHash -LiteralPath $stagedExe -Algorithm SHA256).Hash -ne $hash) { throw 'Staged app hash mismatch.' }
    $entries += [pscustomobject]@{ Path='MSX Studio.exe'; Bytes=(Get-Item -LiteralPath $stagedExe).Length; SHA256=$hash.ToLowerInvariant() }
    [ordered]@{ Format=1; Product='MSX Studio'; Version=$version; PreviewOnly=[bool]$PreviewOnly; Files=$entries; GeneratedFiles=@(@{Path='workspace-location.txt';Format='MSX-STUDIO-WORKSPACE/1';Purpose='Selected data folder'}) } |
        ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $payload 'payload-manifest.json') -Encoding UTF8

    $compilerArguments = @(
        '--quiet-progress', '--no-ide-signtools', ('--define=PayloadRoot=' + $payload), ('--define=PackageOutput=' + $output),
        ('--define=AppVersion=' + $version), ('--define=AppPlatform=' + $Architecture),
        (Join-Path $PSScriptRoot 'MSX-Studio.iss')
    )
    if ($PreviewOnly) { $compilerArguments = @('--define=PreviewOnly=1') + $compilerArguments }
    Invoke-LoggedNative $compiler $compilerArguments (Join-Path $run 'inno-build.log')
    $setup = Join-Path $output "MSX-Studio-$version-windows-$Architecture-Setup.exe"
    if (-not (Test-Path -LiteralPath $setup -PathType Leaf)) { throw 'Installer output missing.' }
    $setupSignature = Get-AuthenticodeSignature -LiteralPath $setup
    if ($RequireSigned -and $setupSignature.Status -ne 'Valid') { throw 'RequireSigned: setup does not have a valid trusted Authenticode signature.' }
    $appName = if ($Architecture -eq 'arm64') { "MSX-Studio-$version-windows-arm64.exe" } else { "MSX-Studio-$version.exe" }
    $portable = Join-Path $output $appName
    Copy-Item -LiteralPath $executable -Destination $portable
    $result = [ordered]@{
        Version=$version; Target=$target; Staging=$run; PayloadFiles=$entries.Count; PreviewOnly=[bool]$PreviewOnly; SourceFingerprint=$sourceFingerprint
        Authenticode=[ordered]@{Application=[string]$appSignature.Status;Installer=[string]$setupSignature.Status;Required=[bool]$RequireSigned}
        Portable=[ordered]@{ Path=$portable; Bytes=(Get-Item -LiteralPath $portable).Length; SHA256=(Get-FileHash -LiteralPath $portable -Algorithm SHA256).Hash }
        Installer=[ordered]@{ Path=$setup; Bytes=(Get-Item -LiteralPath $setup).Length; SHA256=(Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash }
    }
    $result | ConvertTo-Json -Depth 5 | Tee-Object -FilePath (Join-Path $run 'package-result.json')
}
finally {
    Set-Location -LiteralPath $previousLocation
    $env:CARGO_TARGET_DIR = $savedTarget
    [Environment]::SetEnvironmentVariable($flagsName, $savedTargetFlags)
    $env:RUSTFLAGS = $savedRustFlags
    $env:CARGO_ENCODED_RUSTFLAGS = $savedEncodedFlags
}
