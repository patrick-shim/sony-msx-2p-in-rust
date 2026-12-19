#Requires -Version 7.4
# Verify a trusted package from this build without modifying /Applications or user data.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Package,
    [switch]$WithoutSoftwareDatabase
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-StrictMode -Version Latest
if (-not $IsMacOS) { throw 'Testing the universal installer requires macOS.' }
$pkg = (Resolve-Path -LiteralPath $Package).Path
$run = [IO.Directory]::CreateTempSubdirectory('msx-check-mac-').FullName
$marker = Join-Path $run 'OWNER.txt'
$id = [Guid]::NewGuid().ToString('N')
[IO.File]::WriteAllText($marker, $id)
try {
    $expanded = Join-Path $run 'expanded'
    & /usr/sbin/pkgutil --expand-full $pkg $expanded
    $receipt = ([xml][IO.File]::ReadAllText((Join-Path $expanded 'PackageInfo'))).DocumentElement
    $app = Join-Path $expanded 'Payload/MSX Studio.app'
    $exe = Join-Path $app 'Contents/MacOS/MSX Studio'
    $resources = Join-Path $app 'Contents/Resources'
    $info = Join-Path $app 'Contents/Info.plist'
    $version = & /usr/bin/plutil -extract CFBundleShortVersionString raw -o - $info
    if ($receipt.GetAttribute('identifier') -cne 'io.github.patrick-shim.msx-studio.pkg' -or
        $receipt.GetAttribute('install-location') -cne '/Applications' -or
        $receipt.GetAttribute('version') -cne $version -or
        [IO.Path]::GetFileName($pkg) -cne "MSX-Studio-$version-macos-universal.pkg") {
        throw 'Unexpected macOS package identifier, destination or version.'
    }
    & /usr/bin/lipo $exe -verify_arch arm64 x86_64
    & /usr/bin/codesign --verify --strict --all-architectures $app

    # Check the extracted files against the checkout, independent of the packaged manifest.
    $manifest = [IO.File]::ReadAllText((Join-Path $PSScriptRoot '../seed/manifest.json')) | ConvertFrom-Json
    foreach ($file in $manifest) {
        $path = Join-Path $resources "assets/$($file.Path)"
        if ($WithoutSoftwareDatabase -and $file.Path -ceq 'local/catalogs/softwaredb.xml') {
            if (Test-Path -LiteralPath $path) { throw 'Unexpected software database.' }
        } elseif ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $file.SHA256) {
            throw "Unexpected packaged resource: $($file.Path)"
        }
    }

    # Specify the native slice explicitly so Rosetta cannot hide a missing dependency.
    $arch = & /usr/bin/uname -m
    if ($arch -notin 'arm64','x86_64') { throw "Unsupported host architecture: $arch" }
    $help = & /usr/bin/arch "-$arch" $exe --help
    if ($help -notmatch '^sony-msx-desktop .*--workspace') { throw 'Desktop startup probe failed.' }
    $workspace = Join-Path $run 'User data'
    & /usr/bin/arch "-$arch" $exe --initialize-workspace --workspace $workspace
    foreach ($file in $manifest) {
        if ($WithoutSoftwareDatabase -and $file.Path -ceq 'local/catalogs/softwaredb.xml') { continue }
        if ((Get-FileHash -LiteralPath (Join-Path $workspace $file.Path)).Hash -ne $file.SHA256) {
            throw "Missing starter resource: $($file.Path)"
        }
    }
    $battery = (Get-ChildItem -LiteralPath "$workspace/local/saves" -Filter '*.sram').FullName
    $changed = [IO.File]::ReadAllBytes($battery)
    $changed[120] = 91
    [IO.File]::WriteAllBytes($battery, $changed)
    $expected = (Get-FileHash -LiteralPath $battery).Hash
    & /usr/bin/arch "-$arch" $exe --initialize-workspace --workspace $workspace
    if ((Get-FileHash -LiteralPath $battery).Hash -ne $expected) { throw 'Upgrade reset slot-2 SRAM.' }
    Write-Output "Verified MSX Studio $version universal package and launched the $arch executable."
} finally {
    $path = (Resolve-Path -LiteralPath $run).Path
    if ($path -cne $run -or [IO.Path]::GetDirectoryName($path) -cne [IO.Path]::GetTempPath().TrimEnd('/') -or
        (Get-Item -LiteralPath $run -Force).LinkType -or [IO.File]::ReadAllText($marker) -cne $id) {
        throw "Test staging ownership changed, refusing cleanup of $run"
    }
    Remove-Item -LiteralPath $path -Recurse -Force
}
