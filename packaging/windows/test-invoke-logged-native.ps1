# Offline regression for native argument quoting, logs, exit codes and child-only waiting.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'Invoke-LoggedNative.ps1')
$shell = (Get-Process -Id $PID).Path
$scratchParent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
$scratch = Join-Path $scratchParent ('msx-native-log-tests-' + [Guid]::NewGuid().ToString('N') + ' ' + [char]0xc800)
$null = New-Item -ItemType Directory -Path $scratch
$marker = Join-Path $scratch 'OWNER.txt'
$identity = [Guid]::NewGuid().ToString('N')
[IO.File]::WriteAllText($marker, $identity)
$descendant = $null

function Check([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

try {
    $receiver = Join-Path $scratch 'receive arguments.ps1'
    [IO.File]::WriteAllText($receiver, @'
$ErrorActionPreference = 'Stop'
$nativeArguments = foreach ($argument in [Environment]::GetCommandLineArgs()) {
    ConvertTo-Json -InputObject ([string]$argument) -Compress
}
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'received.json'),
    ('[' + ($nativeArguments -join ',') + ']'))
[Console]::Out.WriteLine('stdout marker')
[Console]::Error.WriteLine('stderr marker')
exit ([int][IO.File]::ReadAllText((Join-Path $PSScriptRoot 'exit-code.txt')))
'@, [Text.UTF8Encoding]::new($true))
    $expected = @('', 'two words', 'plain', 'embedded "quote"', 'backslash\"quote', 'C:\path with spaces\', ('unicode ' + [char]0xc800), '')
    $arguments = @('-NoProfile', '-NonInteractive', '-File', $receiver) + $expected
    [IO.File]::WriteAllText((Join-Path $scratch 'exit-code.txt'), '0')
    $log = Join-Path $scratch 'success.log'
    $output = Invoke-LoggedNative $shell $arguments $log
    $received = [string[]](ConvertFrom-Json -InputObject ([IO.File]::ReadAllText((Join-Path $scratch 'received.json'))))
    Check ($received.Count -ge $expected.Count) ('Child lost command-line arguments: ' + (ConvertTo-Json -InputObject $received -Compress))
    for ($index = 0; $index -lt $expected.Count; $index++) {
        Check ($received[$received.Count - $expected.Count + $index] -ceq $expected[$index]) ('Argument did not round-trip: ' + $index)
    }
    $combined = [IO.File]::ReadAllText($log + '.stdout') + [IO.File]::ReadAllText($log + '.stderr')
    Check ($output -is [string]) 'Native logging leaked non-text pipeline output.'
    Check ($output -ceq $combined -and [IO.File]::ReadAllText($log) -ceq $combined) 'Returned and saved output differ from the captured streams.'
    Check ($combined.Contains('stdout marker') -and $combined.Contains('stderr marker')) 'A redirected stream was lost.'
    Check (([IO.File]::ReadAllBytes($log) | Select-Object -First 3) -join ',' -ne '239,187,191') 'Combined log unexpectedly has a UTF-8 BOM.'

    [IO.File]::WriteAllText((Join-Path $scratch 'exit-code.txt'), '17')
    $null = Invoke-LoggedNative $shell $arguments (Join-Path $scratch 'accepted.log') @(0, 17)
    [IO.File]::WriteAllText((Join-Path $scratch 'exit-code.txt'), '23')
    $failure = ''
    $failedLog = Join-Path $scratch 'rejected.log'
    try { $null = Invoke-LoggedNative $shell $arguments $failedLog }
    catch { $failure = $_.Exception.Message }
    Check ($failure.Contains('failed with exit code 23') -and $failure.Contains($failedLog)) 'Rejected exit code did not identify its status and log.'
    Check ([IO.File]::ReadAllText($failedLog).Contains('stderr marker')) 'Rejected command lost its diagnostic log.'

    $holder = Join-Path $scratch 'finite descendant.ps1'
    [IO.File]::WriteAllText($holder, @'
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'descendant-ready.txt'), 'ready')
$deadline = [DateTime]::UtcNow.AddSeconds(4)
while ([DateTime]::UtcNow -lt $deadline -and -not (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'stop-descendant.txt'))) {
    Start-Sleep -Milliseconds 20
}
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'descendant-exited.txt'), 'finished')
'@, [Text.UTF8Encoding]::new($true))
    $launcher = Join-Path $scratch 'launch descendant.ps1'
    [IO.File]::WriteAllText($launcher, @'
$ErrorActionPreference = 'Stop'
$shell = (Get-Process -Id $PID).Path
$holder = Join-Path $PSScriptRoot 'finite descendant.ps1'
$start = [Diagnostics.ProcessStartInfo]::new()
$start.FileName = $shell
$start.Arguments = '-NoProfile -NonInteractive -File "' + $holder + '"'
$start.UseShellExecute = $true
$start.WindowStyle = [Diagnostics.ProcessWindowStyle]::Hidden
$child = [Diagnostics.Process]::Start($start)
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'descendant.pid'), [string]$child.Id)
$deadline = [DateTime]::UtcNow.AddSeconds(3)
while (-not (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'descendant-ready.txt'))) {
    if ([DateTime]::UtcNow -ge $deadline) { throw 'Descendant did not start.' }
    Start-Sleep -Milliseconds 10
}
$child.Dispose()
[Console]::Out.WriteLine('direct child exited')
exit 0
'@, [Text.UTF8Encoding]::new($true))
    $descendantLog = Join-Path $scratch 'descendant.log'
    $null = Invoke-LoggedNative $shell @('-NoProfile', '-NonInteractive', '-File', $launcher) $descendantLog
    Check (-not (Test-Path -LiteralPath (Join-Path $scratch 'descendant-exited.txt'))) 'Native invocation waited for a descendant after its direct child exited.'
    Check ([IO.File]::ReadAllText($descendantLog).Contains('direct child exited')) 'Direct-child output was not complete when invocation returned.'
    Write-Output 'Native logging: quoting, both streams, accepted/rejected exits and child-only waiting passed.'
}
finally {
    # Signal and join only this finite owned descendant before removing its files.
    [IO.File]::WriteAllText((Join-Path $scratch 'stop-descendant.txt'), 'stop')
    $pidFile = Join-Path $scratch 'descendant.pid'
    if (Test-Path -LiteralPath $pidFile) {
        $descendantId = [int][IO.File]::ReadAllText($pidFile)
        try { $descendant = [Diagnostics.Process]::GetProcessById($descendantId) }
        catch [ArgumentException] { $descendant = $null }
        if ($null -ne $descendant) {
            try {
                if (-not $descendant.WaitForExit(6000)) { throw 'Owned finite descendant did not exit; preserving its test directory.' }
            }
            finally { $descendant.Dispose() }
        }
    }
    $resolved = (Resolve-Path -LiteralPath $scratch).Path
    if ($resolved -eq [IO.Path]::GetFullPath($scratch) -and
        [IO.Path]::GetDirectoryName($resolved) -eq $scratchParent -and
        -not ((Get-Item -LiteralPath $scratch -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -and
        [IO.File]::ReadAllText($marker) -eq $identity -and
        @(Get-ChildItem -LiteralPath $scratch -Recurse -Force -Attributes ReparsePoint).Count -eq 0) {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
    else { throw 'Refusing cleanup: native logging test directory ownership changed.' }
}
