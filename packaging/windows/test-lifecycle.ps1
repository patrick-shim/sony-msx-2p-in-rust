# Uses only a unique fixture AppId/shortcut and caller-owned temporary roots.
# Installation is opt-in; no payload executable is ever launched.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$BuildRoot,
    [Parameter(Mandatory)][string]$InnoCompiler,
    [string]$BaselinePayload,
    [string]$CandidatePayload,
    [switch]$RunInstallLifecycle
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'Invoke-LoggedNative.ps1')
. (Join-Path $PSScriptRoot 'Inspect-Pe.ps1')
$root = (Resolve-Path -LiteralPath $BuildRoot).Path
$tempPrefix = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
if (-not $root.StartsWith($tempPrefix, [StringComparison]::OrdinalIgnoreCase) -or
    -not (Test-Path -LiteralPath (Join-Path $root 'OWNER.txt') -PathType Leaf)) {
    throw 'Lifecycle fixtures require a caller-owned temporary BuildRoot with OWNER.txt.'
}
$ancestor = $root
while ($ancestor) {
    if ((Get-Item -LiteralPath $ancestor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw 'Lifecycle BuildRoot must have no reparse ancestors.'
    }
    $ancestor = [IO.Path]::GetDirectoryName($ancestor)
}
if ([bool]$BaselinePayload -ne [bool]$CandidatePayload) {
    throw 'Supply both baseline and candidate payload directories, or neither for synthetic fixture checks.'
}
$compiler = (Resolve-Path -LiteralPath $InnoCompiler).Path
$signature = Get-AuthenticodeSignature -LiteralPath $compiler
if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'Pyrsys B\.V\.' -or
    (& $compiler '--version' | Out-String).Trim() -ne '7.1.1') {
    throw 'Use the verified official Inno Setup 7.1.1 compiler.'
}
$identity = [Guid]::NewGuid().ToString('N')
$run = Join-Path $root ('lifecycle-fixture-' + $identity)
$app = Join-Path $run ('program ' + [char]0xc571 + ' with spaces')
$data = Join-Path $run ('chosen data ' + [char]0xc800 + [char]0xc7a5)
$null = New-Item -ItemType Directory -Path $run, $data
[IO.File]::WriteAllText((Join-Path $run 'OWNER.txt'), $identity)
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\MSXStudio.ReleaseFixture.' + $identity + '_is1'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) ('MSX Studio Release Fixture ' + $identity + '.lnk')
if ((Test-Path -LiteralPath $key) -or (Test-Path -LiteralPath $shortcut)) { throw 'Fixture identity already exists.' }
$syntheticSeeds = @('assets/local/bios/fixture.rom','assets/roms/fmpac/fixture.rom','assets/local/saves/fixture.sram')

function Copy-FixturePayload([string]$SourceRoot, [string]$Destination, [string]$SyntheticVersion) {
    $null = New-Item -ItemType Directory -Path $Destination -Force
    if (-not $SourceRoot) {
        $null = New-Item -ItemType Directory -Path (Join-Path $Destination 'assets'), (Join-Path $Destination 'notices')
        [IO.File]::WriteAllText((Join-Path $Destination 'MSX Studio.exe'), 'NOT EXECUTABLE - lifecycle fixture ' + $SyntheticVersion)
        foreach ($relative in @('assets/fixture.txt','notices/fixture.txt','NOTICES.txt')) {
            [IO.File]::WriteAllText((Join-Path $Destination $relative), 'Synthetic installation fixture only.')
        }
        foreach ($relative in $syntheticSeeds) {
            $file = Join-Path $Destination $relative
            $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($file))
            [IO.File]::WriteAllText($file, $SyntheticVersion)
        }
        [IO.File]::WriteAllText((Join-Path $Destination 'payload-manifest.json'), ('{"Version":"' + $SyntheticVersion + '","Fixture":true}'))
        return $SyntheticVersion
    }
    $source = (Resolve-Path -LiteralPath $SourceRoot).Path
    $manifestPath = Join-Path $source 'payload-manifest.json'
    $manifest = ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($manifestPath))
    if ($manifest.Product -ne 'MSX Studio' -or $manifest.PreviewOnly -or $manifest.Files.Count -gt 64 -or
        $manifest.Version -notmatch '^\d+\.\d+\.\d+$') { throw 'Invalid real release payload manifest.' }
    foreach ($entry in $manifest.Files) {
        $relative = [string]$entry.Path
        if ([IO.Path]::IsPathRooted($relative) -or ($relative -split '[\\/]') -contains '..') {
            throw 'Payload manifest escaped its release root.'
        }
        $from = Join-Path $source $relative
        if ((Get-Item -LiteralPath $from -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw 'Release payload entries must not be links.'
        }
        if ((Get-Item -LiteralPath $from).Length -ne $entry.Bytes -or
            (Get-FileHash -LiteralPath $from -Algorithm SHA256).Hash -ne $entry.SHA256) {
            throw ('Release payload hash mismatch: ' + $relative)
        }
        $to = Join-Path $Destination $relative
        $null = New-Item -ItemType Directory -Path (Split-Path -Parent $to) -Force
        Copy-Item -LiteralPath $from -Destination $to
    }
    Copy-Item -LiteralPath $manifestPath -Destination (Join-Path $Destination 'payload-manifest.json')
    $pe = Get-PeMetadata (Join-Path $Destination 'MSX Studio.exe')
    if ($pe.Version.ProductVersion -ne $manifest.Version) { throw 'Real payload PE version disagrees with manifest.' }
    return $manifest.Version
}
function Snapshot-Data {
    $result = [ordered]@{}
    foreach ($file in Get-ChildItem -LiteralPath $data -Recurse -File | Sort-Object FullName) {
        if ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected link in fixture data.' }
        $relative = $file.FullName.Substring($data.Length).TrimStart('\')
        $result[$relative] = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash
    }
    return ($result | ConvertTo-Json -Compress)
}
function Check-Locator {
    $text = [IO.File]::ReadAllText((Join-Path $app 'workspace-location.txt')) -replace "`r`n", "`n"
    if ($text -ne ('MSX-STUDIO-WORKSPACE/1' + "`n" + $data + "`n")) { throw 'Installer locator lost the remembered Unicode data folder.' }
}
function Check-StarterAssets {
    if ($BaselinePayload) { return }
    foreach ($relative in $syntheticSeeds) {
        if ([IO.File]::ReadAllText((Join-Path $app $relative)) -ne $v1) {
            throw "Setup overwrote an installed starter asset: $relative"
        }
    }
}
function Check-Shortcut {
    $shell = New-Object -ComObject WScript.Shell
    $link = $shell.CreateShortcut($shortcut)
    if ($link.TargetPath -ne (Join-Path $app 'MSX Studio.exe') -or $link.Arguments -ne ('--workspace "' + $data + '"')) {
        throw 'Fixture shortcut target or workspace arguments are wrong.'
    }
}
$installed = $false
try {
    $v1 = Copy-FixturePayload $BaselinePayload (Join-Path $run 'baseline') '0.0.1'
    $v2 = Copy-FixturePayload $CandidatePayload (Join-Path $run 'candidate') '0.0.2'
    if ([version]$v2 -le [version]$v1) { throw 'The candidate version must be newer than the baseline.' }
    foreach ($versioned in @(@('baseline',$v1), @('candidate',$v2))) {
        $name = $versioned[0]; $version = $versioned[1]
        $out = Join-Path $run ($name + '-setup')
        $null = New-Item -ItemType Directory -Path $out
        $arguments = @('--quiet-progress','--no-ide-signtools','--define=LifecycleFixture=1',('--define=FixtureIdentity=' + $identity),
            ('--define=FixtureRoot=' + $run), ('--define=PayloadRoot=' + (Join-Path $run $name)),
            ('--define=PackageOutput=' + $out), ('--define=AppVersion=' + $version), (Join-Path $PSScriptRoot 'MSX-Studio.iss'))
        if ($name -eq 'baseline') { $arguments = @('--define=LegacyFixture=1') + $arguments }
        Invoke-LoggedNative $compiler $arguments (Join-Path $run ($name + '-compile.log'))
    }
    if (-not $RunInstallLifecycle) {
        [ordered]@{CompiledOnly=$true;Identity=$identity;Root=$run;BaselineVersion=$v1;CandidateVersion=$v2} | ConvertTo-Json
        return
    }
    $seedHash = (Get-FileHash -LiteralPath (Join-Path $PSScriptRoot '../seed/roms/fmpac/fmpac.rom')).Hash.ToLowerInvariant()
    foreach ($relative in @('local/settings/desktop-preferences.txt','local/saves/fmpac.pac',
        "local/saves/cart2-FMPAC-$seedHash.sram",'roms/fmpac/fmpac.rom','disks/writable.dsk','roms/user-game.rom')) {
        $file = Join-Path $data $relative
        $null = New-Item -ItemType Directory -Path (Split-Path -Parent $file) -Force
        [IO.File]::WriteAllText($file, 'USER DATA - must remain unchanged - ' + $relative)
    }
    $before = Snapshot-Data
    $baseSetup = Join-Path $run "baseline-setup/MSX-Studio-$v1-windows-x64-Setup.exe"
    $newSetup = Join-Path $run "candidate-setup/MSX-Studio-$v2-windows-x64-Setup.exe"
    $common = @('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/SP-',('/LIFECYCLEFIXTURE=' + $identity))
    # The unique compile-time defaults and token guard keep even a failed
    # remembered-directory regression away from the person's real installation.
    $installed = $true
    Invoke-LoggedNative $baseSetup ($common + @(('/DIR=' + $app),('/DATADIR=' + $data),('/LOG=' + (Join-Path $run 'install.log')))) (Join-Path $run 'install-process.log')
    if (Test-Path -LiteralPath (Join-Path $app 'workspace-location.txt')) { throw 'Legacy baseline unexpectedly had a locator.' }
    Check-StarterAssets
    Check-Shortcut
    if ((Snapshot-Data) -ne $before) { throw 'Clean installation changed existing user data.' }
    [IO.File]::WriteAllText((Join-Path $app 'unknown-user-file.txt'), 'KEEP THIS UNKNOWN APP FILE')
    # Repeat the updater handoff when the launching process has already exited.
    $prior = Start-Process -FilePath $compiler -ArgumentList '--version' -WindowStyle Hidden -PassThru -Wait
    $priorId = $prior.Id
    $prior.Dispose()
    Invoke-LoggedNative $newSetup ($common + @("/UPDATEPID=$priorId",('/LOG=' + (Join-Path $run 'upgrade.log')))) (Join-Path $run 'upgrade-process.log')
    Check-StarterAssets
    Check-Locator
    Check-Shortcut
    if ((Get-FileHash -LiteralPath (Join-Path $app 'MSX Studio.exe')).Hash -ne
        (Get-FileHash -LiteralPath (Join-Path $run 'candidate/MSX Studio.exe')).Hash) { throw 'Upgrade did not install the candidate executable.' }
    if ((Snapshot-Data) -ne $before) { throw 'Upgrade changed user data.' }
    if ((Test-Path -LiteralPath (Join-Path $run 'program-default')) -or (Test-Path -LiteralPath (Join-Path $run 'data-default'))) {
        throw 'Upgrade forgot the previously selected directories.'
    }
    # A second candidate installation exercises the already-existing locator
    # and the merged uninstall log, not just migration from a missing locator.
    Invoke-LoggedNative $newSetup ($common + @(('/LOG=' + (Join-Path $run 'reinstall.log')))) (Join-Path $run 'reinstall-process.log')
    Check-StarterAssets
    Check-Locator
    Check-Shortcut
    if ((Snapshot-Data) -ne $before) { throw 'Reinstallation changed user data.' }
    Invoke-LoggedNative (Join-Path $app 'unins000.exe') @('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART',('/LOG=' + (Join-Path $run 'uninstall.log'))) (Join-Path $run 'uninstall-process.log')
    $installed = $false
    if ((Snapshot-Data) -ne $before -or -not (Test-Path -LiteralPath (Join-Path $app 'unknown-user-file.txt'))) { throw 'Uninstall changed user or unknown files.' }
    if ((Test-Path -LiteralPath $key) -or (Test-Path -LiteralPath $shortcut) -or
        (Test-Path -LiteralPath (Join-Path $app 'MSX Studio.exe')) -or
        (Test-Path -LiteralPath (Join-Path $app 'workspace-location.txt'))) { throw 'Uninstall left an owned registration/shortcut/executable/locator.' }
    $result = [ordered]@{Passed=$true;Identity=$identity;Root=$run;RealPayloads=[bool]$BaselinePayload;
        BaselineVersion=$v1;CandidateVersion=$v2;LegacyBaselineLocator=$false;DataPreserved=$true;ReinstallPassed=$true;InstalledLocatorRemoved=$true;PayloadsNeverLaunched=$true}
    $result | ConvertTo-Json | Tee-Object -FilePath (Join-Path $run 'LIFECYCLE-RESULT.json')
}
finally {
    # Clean only this fixture identity after failures; never search for or stop
    # processes, and never invoke another installation's uninstaller.
    if ($installed -and (Test-Path -LiteralPath (Join-Path $app 'unins000.exe'))) {
        Invoke-LoggedNative (Join-Path $app 'unins000.exe') @('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART') (Join-Path $run 'failure-uninstall.log')
    }
}
