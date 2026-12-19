$ErrorActionPreference = 'Stop'
$workspaceRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$localRoot = Join-Path $workspaceRoot 'local'
$checked = 0
$manifestNames = @('reference-source-manifest.json','asset-manifest.json')
if (Test-Path -LiteralPath (Join-Path $localRoot 'catalogs/source-manifest.json') -PathType Leaf) {
    $manifestNames += 'catalogs/source-manifest.json'
}
foreach ($manifestName in $manifestNames) {
    $entries = Get-Content -LiteralPath (Join-Path $localRoot $manifestName) -Raw | ConvertFrom-Json
    foreach ($entry in $entries) {
        $current = (Get-FileHash -LiteralPath $entry.Source -Algorithm SHA256).Hash
        if ($current -ne $entry.SHA256) { throw "Read-only reference differs from recorded hash: $($entry.Source)" }
        if ($entry.PSObject.Properties.Name -contains 'Destination') {
            $copied = (Get-FileHash -LiteralPath $entry.Destination -Algorithm SHA256).Hash
            if ($copied -ne $entry.SHA256) { throw "Local asset differs from imported bytes: $($entry.Destination)" }
        }
        $checked += 1
    }
}
Write-Output "PASS: $checked reference source/asset hashes unchanged; imported copies match."
