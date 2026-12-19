function Invoke-LoggedNative([string]$File, [string[]]$Arguments, [string]$Log, [int[]]$AcceptedExitCodes = @(0)) {
    # Windows PowerShell 5 treats native stderr as ErrorRecords. Separate pipe
    # files preserve normal compiler diagnostics without weakening error handling.
    $quoted = foreach ($argument in $Arguments) {
        '"' + [regex]::Replace($argument, '(\\*)("|$)', {
            param($match)
            $slashes = $match.Groups[1].Value
            if ($match.Groups[2].Value -eq '"') { return $slashes + $slashes + '\"' }
            return $slashes + $slashes
        }) + '"'
    }
    $standardOutput = $Log + '.stdout'
    $standardError = $Log + '.stderr'
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $File
    $start.Arguments = $quoted -join ' '
    $start.WorkingDirectory = (Get-Location).Path
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.WindowStyle = [Diagnostics.ProcessWindowStyle]::Hidden
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $start
    $outputFile = $null
    $errorFile = $null
    try {
        # Start-Process -Wait waits for the whole descendant job on Windows.
        # A compiler/installer may finish while its console host is still alive.
        # Own the child and both stream copies so exit never races a PowerShell
        # redirection writer. Concurrent copies also prevent full-pipe deadlocks.
        $outputFile = [IO.File]::Open($standardOutput, [IO.FileMode]::Create, [IO.FileAccess]::Write, [IO.FileShare]::Read)
        $errorFile = [IO.File]::Open($standardError, [IO.FileMode]::Create, [IO.FileAccess]::Write, [IO.FileShare]::Read)
        if (-not $process.Start()) { throw "Could not start $File" }
        $outputCopy = $process.StandardOutput.BaseStream.CopyToAsync($outputFile)
        $errorCopy = $process.StandardError.BaseStream.CopyToAsync($errorFile)
        $process.WaitForExit()
        [void]$outputCopy.GetAwaiter().GetResult()
        [void]$errorCopy.GetAwaiter().GetResult()
        $outputFile.Dispose(); $outputFile = $null
        $errorFile.Dispose(); $errorFile = $null
        $text = [IO.File]::ReadAllText($standardOutput) + [IO.File]::ReadAllText($standardError)
        [IO.File]::WriteAllText($Log, $text, [Text.UTF8Encoding]::new($false))
        Write-Output $text
        if ($process.ExitCode -notin $AcceptedExitCodes) { throw "$File failed with exit code $($process.ExitCode). Log: $Log" }
    }
    finally {
        if ($null -ne $outputFile) { $outputFile.Dispose() }
        if ($null -ne $errorFile) { $errorFile.Dispose() }
        $process.Dispose()
    }
}
