# Reuse native objects only in the same hosted job. Local builds get fresh staging.
function Get-RunnerTarget {
    $target = $env:CARGO_TARGET_DIR
    if ($env:GITHUB_ACTIONS -cne 'true' -or -not $env:RUNNER_TEMP -or -not $target -or
        -not [IO.Path]::IsPathFullyQualified($env:RUNNER_TEMP) -or
        $target -cne (Join-Path $env:RUNNER_TEMP 'target') -or
        -not (Test-Path -LiteralPath $target -PathType Container)) {
        return $null
    }
    $parent = Get-Item -LiteralPath $env:RUNNER_TEMP -Force
    $candidate = Get-Item -LiteralPath $target -Force
    if ($parent.LinkType -or $candidate.LinkType -or $candidate.Parent.FullName -cne $parent.FullName) {
        throw 'Refusing linked or redirected runner target.'
    }
    return $candidate.FullName
}
