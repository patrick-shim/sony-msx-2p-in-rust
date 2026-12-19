param(
    [string]$ReferenceRoot = 'D:\Desktop\sony-msx-hbf1xv-codex'
)
$ErrorActionPreference = 'Stop'
$workspaceRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$sourceRoot = (Resolve-Path -LiteralPath $ReferenceRoot).Path
$destinationRoot = [IO.Path]::GetFullPath((Join-Path $workspaceRoot 'local'))
function Assert-NoDestinationLinks([string]$TargetPath) {
    $cursor = [IO.Path]::GetFullPath($TargetPath)
    while ($cursor) {
        $item = Get-Item -LiteralPath $cursor -Force -ErrorAction SilentlyContinue
        if ($null -ne $item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Refusing to write through a destination junction or symbolic link: $cursor"
        }
        $parent = [IO.Path]::GetDirectoryName($cursor)
        if ($parent -eq $cursor) { break }
        $cursor = $parent
    }
}
function Save-ImmutableManifest([string]$TargetPath, [object[]]$Entries) {
    $json = ConvertTo-Json -InputObject $Entries
    if (Test-Path -LiteralPath $TargetPath) {
        $existing = Get-Content -LiteralPath $TargetPath -Raw | ConvertFrom-Json
        $normalized = ConvertTo-Json -InputObject @($existing)
        if ($normalized -ne $json) { throw "Existing baseline differs; refusing to replace it: $TargetPath" }
        return
    }
    $stream = [IO.File]::Open($TargetPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
    try {
        $bytes = [Text.UTF8Encoding]::new($false).GetBytes($json)
        $stream.Write($bytes, 0, $bytes.Length)
    } finally { $stream.Dispose() }
}
if ($destinationRoot.StartsWith($sourceRoot + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase) -or $destinationRoot -eq $sourceRoot) {
    throw 'The destination must never be inside the read-only reference.'
}
$biosNames = @('f1xvbios.rom','f1xvext.rom','f1xvkdr.rom','f1xvdisk.rom','f1xvmus.rom','f1xvkfn.rom','f1xvfirm.rom')
$fixtureNames = @('zexall.com','zexdoc.com','LICENSE','README.md')
$copyPlan = @()
foreach ($name in $biosNames) {
    $copyPlan += [pscustomobject]@{Source=(Join-Path $sourceRoot "bios\$name"); Destination=(Join-Path $destinationRoot "bios\$name")}
}
foreach ($name in $fixtureNames) {
    $copyPlan += [pscustomobject]@{Source=(Join-Path $sourceRoot "references\zexall\$name"); Destination=(Join-Path $destinationRoot "exercisers\$name")}
}
$copyPlan += [pscustomobject]@{
    Source=(Join-Path $sourceRoot 'roms\fmpac.rom')
    Destination=(Join-Path $workspaceRoot 'roms\fmpac\fmpac.rom')
    FmPac=$true
}
foreach ($entry in $copyPlan) {
    if (-not (Test-Path -LiteralPath $entry.Source -PathType Leaf)) { throw "Missing source asset: $($entry.Source)" }
    Assert-NoDestinationLinks $entry.Destination
}
Assert-NoDestinationLinks (Join-Path $destinationRoot 'asset-manifest.json')
Assert-NoDestinationLinks (Join-Path $destinationRoot 'reference-source-manifest.json')
New-Item -ItemType Directory -Path (Join-Path $destinationRoot 'bios'),(Join-Path $destinationRoot 'exercisers'),(Join-Path $workspaceRoot 'roms\fmpac') -Force | Out-Null
$manifest = foreach ($entry in $copyPlan) {
    $before = (Get-FileHash -LiteralPath $entry.Source -Algorithm SHA256).Hash
    if ($entry.FmPac -and ($before -ne '3CFE44646B69A622656B96305F1B975F48CA018839F7946895F7A1352D9720AA' -or (Get-Item -LiteralPath $entry.Source).Length -ne 65536)) {
        throw 'FM-PAC ROM identity is not the verified 64 KiB PAC2OPLL image; refusing to import it.'
    }
    if (Test-Path -LiteralPath $entry.Destination) {
        if ((Get-FileHash -LiteralPath $entry.Destination -Algorithm SHA256).Hash -ne $before) {
            throw "Existing local asset differs; refusing to overwrite it: $($entry.Destination)"
        }
    } else {
        $inputStream = [IO.File]::OpenRead($entry.Source)
        try {
            $outputStream = [IO.File]::Open($entry.Destination, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
            try { $inputStream.CopyTo($outputStream) } finally { $outputStream.Dispose() }
        } finally { $inputStream.Dispose() }
    }
    $copied = (Get-FileHash -LiteralPath $entry.Destination -Algorithm SHA256).Hash
    if ($before -ne $copied) { throw "Copy checksum mismatch: $($entry.Source)" }
    if ($entry.FmPac) {
        [pscustomobject]@{
            Source=$entry.Source;Destination=$entry.Destination;Bytes=65536;Mapper='FMPAC'
            SHA1=(Get-FileHash -LiteralPath $entry.Source -Algorithm SHA1).Hash
            SHA256=$before;IdentityReference='https://openmsx.org/manual/setup.html'
        }
    } else {
        [pscustomobject]@{Source=$entry.Source;Destination=$entry.Destination;SHA256=$before}
    }
}
Save-ImmutableManifest (Join-Path $destinationRoot 'asset-manifest.json') @($manifest)
$sourceFiles = @(Get-ChildItem -LiteralPath (Join-Path $sourceRoot 'src') -Recurse -File)
$sourceFiles += Get-Item -LiteralPath (Join-Path $sourceRoot 'CMakeLists.txt'),(Join-Path $sourceRoot 'README.md'),(Join-Path $sourceRoot 'AGENTS.md')
$sourceManifest = foreach ($file in $sourceFiles) {
    [pscustomobject]@{Source=$file.FullName;SHA256=(Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash}
}
Save-ImmutableManifest (Join-Path $destinationRoot 'reference-source-manifest.json') @($sourceManifest)
Write-Output "Imported $($manifest.Count) verified assets; recorded $($sourceManifest.Count) read-only source hashes."
