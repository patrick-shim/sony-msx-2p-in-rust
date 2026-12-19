#Requires -Version 7.4
# Cross-platform offline package checks. Reads the snapshot, never a live workspace.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'Copy-ReleaseResources.ps1')

function Assert-MacResources {
    $template = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'macos/Info.plist'))
    $plist = [xml]$template.Replace('@VERSION@', '1.2.3')
    $dict = $plist.SelectSingleNode('/plist/dict')
    foreach ($field in @(
        @('CFBundleExecutable', 'MSX Studio'), @('CFBundleIconFile','msx-studio.icns'),
        @('CFBundleVersion','1.2.3'), @('CFBundleShortVersionString','1.2.3')
    )) {
        $node = $dict.SelectSingleNode("key[text()='$($field[0])']/following-sibling::*[1]")
        if ($node.InnerText -cne $field[1]) { throw "Bad macOS plist entry $($field[0])" }
    }
    $bytes = [IO.File]::ReadAllBytes((Join-Path $PSScriptRoot 'macos/msx-studio.icns'))
    function SizeAt([int]$offset) { [Net.IPAddress]::NetworkToHostOrder([BitConverter]::ToInt32($bytes, $offset)) }
    $slots = @{icp4=16; ic11=32; icp5=32; ic12=64; ic07=128; ic13=256; ic08=256; ic14=512; ic09=512; ic10=1024}
    if ([Text.Encoding]::ASCII.GetString($bytes,0,4) -cne 'icns' -or (SizeAt 4) -ne $bytes.Length) {
        throw 'Invalid ICNS header.'
    }
    for ($offset = 8; $offset -lt $bytes.Length; $offset += $length) {
        $type = [Text.Encoding]::ASCII.GetString($bytes,$offset,4)
        $length = SizeAt ($offset+4)
        if ($length -lt 32 -or $offset + $length -gt $bytes.Length -or
            [Text.Encoding]::ASCII.GetString($bytes,($offset+9),3) -cne 'PNG' -or
            -not $slots.ContainsKey($type) -or (SizeAt ($offset+24)) -ne $slots[$type] -or
            (SizeAt ($offset+28)) -ne $slots[$type]) { throw "Bad macOS icon frame $type" }
        $slots.Remove($type)
    }
    if ($slots.Count) { throw 'Missing macOS icon frames.' }
}

Assert-MacResources
$run = [IO.Directory]::CreateTempSubdirectory('msx-resources-').FullName
$marker = Join-Path $run 'OWNER.txt'
$id = [Guid]::NewGuid().ToString('N')
[IO.File]::WriteAllText($marker, $id)
try {
    $manifest = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'seed/manifest.json')) | ConvertFrom-Json
    $record = @($manifest | Where-Object { $_.Path -like 'local/saves/*' })
    if ($record.Count -ne 1 -or $record[0].SHA256 -cne '6076aa21b7532200adc5a5f2f19d3ce9f7c658e897ef61f0c00ca82059fcafdc') {
        throw 'Only a blank PAC2 battery may be distributed.'
    }
    foreach ($omit in @($false, $true)) {
        $payload = Join-Path $run "package-omit-xml-$omit"
        $files = @(Copy-ReleaseResources -Payload $payload -Run $run -WithoutSoftwareDatabase:$omit)
        $assets = @($files | Where-Object { $_.Path.StartsWith('assets/') })
        if ($assets.Count -ne (10 - [int]$omit)) { throw 'Unexpected number of seed files.' }
        if (@(Get-ChildItem -LiteralPath $payload -File -Recurse).Count -ne $files.Count) {
            throw 'Unlisted file in the staged payload.'
        }
        foreach ($record in $manifest) {
            $path = Join-Path $payload "assets/$($record.Path)"
            if ($omit -and $record.Path -ceq 'local/catalogs/softwaredb.xml') {
                if (Test-Path -LiteralPath $path) { throw 'Software database omission failed.' }
            } elseif ((Get-FileHash -LiteralPath $path).Hash -ne $record.SHA256) {
                throw "Staged asset differs from its snapshot: $($record.Path)"
            }
        }
        foreach ($name in @('softwaredb-source.txt', 'softwaredb-GPL-2.0.txt')) {
            if ((Test-Path -LiteralPath (Join-Path $payload "notices/$name")) -eq $omit) {
                throw "Incorrect notice selection: $name"
            }
        }
    }
    Write-Output 'Validated blank FM-PAC battery, firmware, optional XML and notices, macOS bundle metadata and 10 icon variants.'
} finally {
    $path = (Resolve-Path -LiteralPath $run).Path
    if ($path -ne $run -or [IO.Path]::GetDirectoryName($path) -ne [IO.Path]::GetTempPath().TrimEnd('\','/') -or
        (Get-Item -LiteralPath $run -Force).LinkType -or [IO.File]::ReadAllText($marker) -ne $id) {
        throw "Test staging ownership changed, refusing cleanup of $run"
    }
    Remove-Item -LiteralPath $path -Recurse -Force
}
