# Repeatable offline release gate. Publication and the real-user upgrade remain
# separate operator actions. The optional lifecycle uses a unique fixture only.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$BuildRoot,
    [Parameter(Mandatory)][string]$InnoCompiler,
    [string]$BaselinePayload,
    [switch]$RunInstallLifecycle,
    [switch]$RequireSigned
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'Invoke-LoggedNative.ps1')
. (Join-Path $PSScriptRoot 'Get-SourceFingerprint.ps1')
$workspace = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
$root = (Resolve-Path -LiteralPath $BuildRoot).Path
$tempPrefix = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
if (-not $root.StartsWith($tempPrefix, [StringComparison]::OrdinalIgnoreCase) -or
    -not (Test-Path -LiteralPath (Join-Path $root 'OWNER.txt') -PathType Leaf)) { throw 'Use an owned temporary BuildRoot.' }
$ancestor = $root
while ($ancestor) {
    if ((Get-Item -LiteralPath $ancestor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'BuildRoot cannot have reparse ancestors.' }
    $ancestor = [IO.Path]::GetDirectoryName($ancestor)
}
if ($RunInstallLifecycle -and -not $BaselinePayload) { throw 'The real release upgrade gate requires the previous real payload.' }
$run = Join-Path $root ('release-verification-' + [Guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $run
$cargo = (Get-Command cargo -CommandType Application).Source
$shell = (Get-Process -Id $PID).Path
$savedTarget = $env:CARGO_TARGET_DIR
$previousLocation = Get-Location
$fingerprint = Get-SourceFingerprint $workspace
try {
    Set-Location -LiteralPath $workspace
    $env:CARGO_TARGET_DIR = Join-Path $root 'target'
    Invoke-LoggedNative $cargo @('fmt','--all','--','--check') (Join-Path $run 'fmt.log')
    Invoke-LoggedNative $cargo @('clippy','--workspace','--all-targets','--locked','--offline','--','-D','warnings') (Join-Path $run 'clippy.log')
    Invoke-LoggedNative $cargo @('test','--workspace','--locked','--offline') (Join-Path $run 'tests.log')
    Invoke-LoggedNative $cargo @('+1.90.0','check','--workspace','--all-targets','--locked','--offline') (Join-Path $run 'rust190.log')
    Invoke-LoggedNative $shell @('-NoProfile','-File',(Join-Path $PSScriptRoot 'test-pe.ps1')) (Join-Path $run 'pe-tests.log')
    Invoke-LoggedNative $shell @('-NoProfile','-File',(Join-Path $PSScriptRoot 'test-invoke-logged-native.ps1')) (Join-Path $run 'native-process-tests.log')
    Invoke-LoggedNative $shell @('-NoProfile','-File',(Join-Path $PSScriptRoot 'test-setup.ps1'),'-BuildRoot',$root,'-InnoCompiler',$InnoCompiler) (Join-Path $run 'pascal-tests.log')
    $packageArguments = @('-NoProfile','-File',(Join-Path $PSScriptRoot 'build-package.ps1'),'-BuildRoot',$root,'-InnoCompiler',$InnoCompiler)
    if ($RequireSigned) { $packageArguments += '-RequireSigned' }
    Invoke-LoggedNative $shell $packageArguments (Join-Path $run 'package.log')
    # Pick the unique result created by this gate, never a preceding package.
    $resultFile = Get-ChildItem -LiteralPath $root -Filter 'package-result.json' -Recurse -File |
        Where-Object { $_.LastWriteTimeUtc -ge (Get-Item -LiteralPath $run).CreationTimeUtc } |
        Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
    if (-not $resultFile) { throw 'Package result from this verification was not found.' }
    $package = ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($resultFile.FullName))
    if ($package.PreviewOnly -or $package.SourceFingerprint -ne $fingerprint) { throw 'Release package inputs changed or were a preview.' }
    if ((Get-SourceFingerprint $workspace) -ne $fingerprint) { throw 'Source changed during release verification; freeze and repeat.' }
    $lifecycleArguments = @('-NoProfile','-File',(Join-Path $PSScriptRoot 'test-lifecycle.ps1'),'-BuildRoot',$root,'-InnoCompiler',$InnoCompiler)
    if ($BaselinePayload) { $lifecycleArguments += @('-BaselinePayload',$BaselinePayload,'-CandidatePayload',(Join-Path $package.Staging 'payload')) }
    if ($RunInstallLifecycle) { $lifecycleArguments += '-RunInstallLifecycle' }
    Invoke-LoggedNative $shell $lifecycleArguments (Join-Path $run 'lifecycle.log')
    $passed = 0; $failed = 0; $ignored = 0
    foreach ($line in [IO.File]::ReadAllLines((Join-Path $run 'tests.log'))) {
        if ($line -match '^test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored;') {
            $passed += [int]$Matches[1]; $failed += [int]$Matches[2]; $ignored += [int]$Matches[3]
        }
    }
    [ordered]@{SourceFingerprint=$fingerprint;Passed=$passed;Failed=$failed;Ignored=$ignored;
        PackageResult=$resultFile.FullName;ActualUpgradeExecuted=[bool]$RunInstallLifecycle;
        SigningRequired=[bool]$RequireSigned;Logs=$run} | ConvertTo-Json |
        Tee-Object -FilePath (Join-Path $run 'RELEASE-RESULT.json')
}
finally {
    Set-Location -LiteralPath $previousLocation
    $env:CARGO_TARGET_DIR = $savedTarget
}
