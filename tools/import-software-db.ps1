param(
    [string]$DatabasePath = 'D:\Desktop\sony-msx-hbf1xv-codex\references\openmsx-21.0\share\softwaredb.xml'
)
$ErrorActionPreference = 'Stop'
$workspaceRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$sourcePath = (Resolve-Path -LiteralPath $DatabasePath).Path
$catalogRoot = [IO.Path]::GetFullPath((Join-Path $workspaceRoot 'local\catalogs'))
$destination = Join-Path $catalogRoot 'softwaredb.xml'
$manifestPath = Join-Path $catalogRoot 'source-manifest.json'

# The database is an optional user-owned local asset, never compiled into or
# distributed with the executable. Only metadata is copied; no emulator runs.
function Assert-NoLinks([string]$TargetPath) {
    $cursor = [IO.Path]::GetFullPath($TargetPath)
    while ($cursor) {
        $item = Get-Item -LiteralPath $cursor -Force -ErrorAction SilentlyContinue
        if ($null -ne $item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Refusing a destination junction or symbolic link: $cursor"
        }
        $parent = [IO.Path]::GetDirectoryName($cursor)
        if ($parent -eq $cursor) { break }
        $cursor = $parent
    }
}
Assert-NoLinks $destination
Assert-NoLinks $manifestPath
if ($sourcePath -eq $destination -or -not (Test-Path -LiteralPath $sourcePath -PathType Leaf)) {
    throw 'Choose an external softwaredb.xml source file.'
}
$sourceFile = Get-Item -LiteralPath $sourcePath
if ($sourceFile.Length -eq 0 -or $sourceFile.Length -gt 16MB) {
    throw 'The local software database must contain 1 byte to 16 MiB.'
}
$sourceHash = (Get-FileHash -LiteralPath $sourcePath -Algorithm SHA256).Hash
$manifest = [ordered]@{
    Format=1; Source=$sourcePath; Destination=$destination
    Bytes=$sourceFile.Length; SHA256=$sourceHash
    Usage='Optional local metadata; not bundled or redistributed with MSX Studio'
}
$json = ConvertTo-Json -InputObject $manifest
if (Test-Path -LiteralPath $manifestPath) {
    $existing = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
    if ((ConvertTo-Json -InputObject $existing) -ne $json) {
        throw "Existing database provenance differs; refusing to replace it: $manifestPath"
    }
}
if (Test-Path -LiteralPath $destination) {
    if ((Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash -ne $sourceHash) {
        throw "Existing local database differs; refusing to overwrite it: $destination"
    }
} else {
    [void][IO.Directory]::CreateDirectory($catalogRoot)
    $inputStream = [IO.File]::OpenRead($sourcePath)
    try {
        $outputStream = [IO.File]::Open($destination, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
        $copied = $false
        try {
            $inputStream.CopyTo($outputStream)
            $outputStream.Flush($true)
            $copied = $true
        } finally {
            $outputStream.Dispose()
            if (-not $copied) { Remove-Item -LiteralPath $destination }
        }
    } finally { $inputStream.Dispose() }
}
if ((Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash -ne $sourceHash -or
    (Get-FileHash -LiteralPath $sourcePath -Algorithm SHA256).Hash -ne $sourceHash) {
    throw 'Software database changed during import; checksum verification failed.'
}
if (-not (Test-Path -LiteralPath $manifestPath)) {
    $stream = [IO.File]::Open($manifestPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
    try {
        $bytes = [Text.UTF8Encoding]::new($false).GetBytes($json)
        $stream.Write($bytes, 0, $bytes.Length)
        $stream.Flush($true)
    } finally { $stream.Dispose() }
}
Write-Output "Imported local ROM metadata ($($sourceFile.Length) bytes, SHA-256 $sourceHash). Source unchanged."
