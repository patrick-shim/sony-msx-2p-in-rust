#Requires -Version 7.4
# Build on a matching Windows worker. Only the checked installer leaves staging.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('x64','arm64')][string]$Architecture,
    [Parameter(Mandatory)][string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'Invoke-LoggedNative.ps1')

$Architecture = $Architecture.ToLowerInvariant()
$target = if ($Architecture -eq 'arm64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
if (-not $IsWindows -or [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() -ne $Architecture) {
    throw "This job needs a native Windows $Architecture worker."
}
if ("host: $target" -notin (& rustc -vV)) { throw "Select the $target Rust toolchain before running this job." }

$temporary = [IO.Path]::GetTempPath().TrimEnd('\')
$output = [IO.Path]::GetFullPath($OutputDirectory).TrimEnd('\')
$parent = [IO.Path]::GetDirectoryName($output)
if ($parent -notin @($temporary, "$env:RUNNER_TEMP".TrimEnd('\')) -or
    (Get-Item -LiteralPath $parent -Force).LinkType -or
    ((Test-Path -LiteralPath $output) -and (Get-Item -LiteralPath $output -Force).LinkType)) {
    throw 'Use an output directory immediately under RUNNER_TEMP or TEMP.'
}

$stage = [IO.Directory]::CreateTempSubdirectory('msxw-').FullName
$marker = Join-Path $stage 'OWNER.txt'
$id = [Guid]::NewGuid().ToString('N')
[IO.File]::WriteAllText($marker, $id)
Push-Location -LiteralPath (Join-Path $PSScriptRoot '../..')
try {
    # The x64 compiler runs under Windows 11 ARM emulation. It builds both
    # setup architectures. The application itself must match the worker.
    $download = Join-Path $stage 'innosetup-7.1.1-x64.exe'
    $url = 'https://github.com/jrsoftware/issrc/releases/download/is-7_1_1/innosetup-7.1.1-x64.exe'
    $sha = '8a5a6711c3766a6e5fb74f280ba0e3551e719ce94538d901fdbd1f8f9920b3f0'
    Invoke-WebRequest -Uri $url -OutFile $download -MaximumRetryCount 2 -RetryIntervalSec 3
    if ((Get-FileHash -LiteralPath $download -Algorithm SHA256).Hash -ne $sha) {
        throw 'Inno Setup download failed the pinned SHA-256 check.'
    }
    $signature = Get-AuthenticodeSignature -LiteralPath $download
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'Pyrsys B\.V\.') {
        throw 'Inno Setup installer publisher check failed.'
    }
    $inno = Join-Path $stage 'inno'
    Invoke-LoggedNative $download @(
        '/PORTABLE=1', '/CURRENTUSER', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/SP-',
        '/NORESTART', '/NOICONS', "/DIR=$inno", ('/LOG=' + (Join-Path $stage 'extract.log'))
    ) (Join-Path $stage 'inno.log')
    $compiler = Join-Path $inno 'ISCC.exe'
    $signature = Get-AuthenticodeSignature -LiteralPath $compiler
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'Pyrsys B\.V\.') {
        throw 'Inno Setup compiler publisher check failed.'
    }

    & cargo fetch --locked --target $target
    & "$PSScriptRoot/test-pe.ps1"
    & "$PSScriptRoot/test-setup.ps1" -BuildRoot $stage -InnoCompiler $compiler
    & "$PSScriptRoot/build-package.ps1" -BuildRoot $stage -InnoCompiler $compiler -Architecture $Architecture

    $packages = @(Get-ChildItem -LiteralPath $stage -Directory -Filter 'package-*')
    if ($packages.Count -ne 1) { throw 'Expected a single package from this build.' }
    $result = Get-Content -LiteralPath (Join-Path $packages[0].FullName 'package-result.json') -Raw | ConvertFrom-Json
    $name = "MSX-Studio-$($result.Version)-windows-$Architecture-Setup.exe"
    $file = Join-Path $packages[0].FullName "output/$name"
    if ($result.PreviewOnly -or $result.Target -ne $target -or $result.Installer.Path -ne $file -or
        (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $result.Installer.SHA256) {
        throw 'Installer target or digest mismatch.'
    }
    # Run the same headless entry point used by Setup with the actual native
    # release executable. Keep the writable workspace beside the payload.
    $application = Join-Path $packages[0].FullName 'payload/MSX Studio.exe'
    $workspace = Join-Path $stage 'Test workspace'
    $arguments = @('--initialize-workspace', '--workspace', $workspace)
    Invoke-LoggedNative $application $arguments (Join-Path $stage 'initialize.log')
    $assets = Get-Content -LiteralPath "$PSScriptRoot/../seed/manifest.json" -Raw | ConvertFrom-Json
    foreach ($asset in $assets) {
        $path = Join-Path $workspace $asset.Path
        if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $asset.SHA256) {
            throw "Missing or damaged asset on first installation: $($asset.Path)"
        }
    }
    $battery = @(Get-ChildItem -LiteralPath (Join-Path $workspace 'local/saves') -File -Filter '*.sram')
    if ($battery.Count -ne 1) { throw 'Expected one starter FM-PAC battery.' }
    $testSave = [IO.File]::ReadAllBytes($battery[0].FullName)
    $testSave[24] = 42
    [IO.File]::WriteAllBytes($battery[0].FullName, $testSave)
    $digest = (Get-FileHash -LiteralPath $battery[0].FullName -Algorithm SHA256).Hash
    Invoke-LoggedNative $application $arguments (Join-Path $stage 'reinitialize.log')
    if ((Get-FileHash -LiteralPath $battery[0].FullName -Algorithm SHA256).Hash -ne $digest) {
        throw 'Reinitializing the workspace replaced a saved game.'
    }
    Write-Output "Validated $($assets.Count) bundled files and FM-PAC save preservation on $Architecture."
    $null = [IO.Directory]::CreateDirectory($output)
    $destination = Join-Path $output $name
    [IO.File]::Copy($file, $destination, $false)
    if ((Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash -ne $result.Installer.SHA256) {
        throw 'Exported installer digest mismatch.'
    }
} finally {
    Pop-Location
    $path = (Resolve-Path -LiteralPath $stage).Path
    if ($path -cne $stage -or [IO.Path]::GetDirectoryName($path) -ne $temporary -or
        (Get-Item -LiteralPath $stage -Force).LinkType -or [IO.File]::ReadAllText($marker) -cne $id) {
        throw "Build staging ownership changed, refusing cleanup of $stage"
    }
    Remove-Item -LiteralPath $path -Recurse -Force
}
