# The only inputs to both installers are the reviewed snapshot and its notices.
# No package script enumerates a live ROM, disk, save or settings directory.
function Copy-ReleaseResources {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Payload,
        [Parameter(Mandatory)][string]$Run,
        [switch]$WithoutSoftwareDatabase
    )
    $workspace = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
    $seed = Join-Path $PSScriptRoot 'seed'
    $entries = [Collections.Generic.List[object]]::new()
    function Copy-PayloadFile([string]$Source, [string]$Relative, [long]$ExpectedBytes, [string]$ExpectedHash) {
        $item = Get-Item -LiteralPath $Source
        if ($item.Length -ne $ExpectedBytes) { throw "Unexpected asset size: $Relative" }
        $actual = (Get-FileHash -LiteralPath $Source -Algorithm SHA256).Hash
        if ($actual -ne $ExpectedHash) { throw "Source asset hash mismatch: $Relative" }
        $destination = Join-Path $payload $Relative
        $null = New-Item -ItemType Directory -Path (Split-Path -Parent $destination) -Force
        Copy-Item -LiteralPath $Source -Destination $destination
        if ((Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash -ne $actual) {
            throw "Staged asset hash mismatch: $Relative"
        }
        $entries.Add([pscustomobject]@{ Path=$Relative.Replace('\','/'); Bytes=$item.Length; SHA256=$actual.ToLowerInvariant() })
    }
    $assetManifest = @(ConvertFrom-Json -InputObject ([IO.File]::ReadAllText((Join-Path $seed 'manifest.json'))))
    $database = 'local/catalogs/softwaredb.xml'
    $rom = 'roms/fmpac/fmpac.rom'
    $identity = (Get-FileHash -LiteralPath (Join-Path $seed $rom) -Algorithm SHA256).Hash.ToLowerInvariant()
    $battery = "local/saves/cart2-FMPAC-$identity.sram"
    $firmware = @(
        @('local/bios/f1xvbios.rom',32768), @('local/bios/f1xvext.rom',16384),
        @('local/bios/f1xvdisk.rom',16384), @('local/bios/f1xvkdr.rom',32768),
        @('local/bios/f1xvmus.rom',16384), @('local/bios/f1xvkfn.rom',262144),
        @('local/bios/f1xvfirm.rom',1048576), @($rom,65536), @($battery,8206)
    )
    if ($assetManifest.Count -ne ($firmware.Count + 1)) { throw 'Unexpected seed manifest size.' }
    foreach ($asset in $firmware) {
        $path = $asset[0]
        $record = @($assetManifest | Where-Object { $_.Path -ceq $path })
        if ($record.Count -ne 1 -or $record[0].Bytes -ne $asset[1]) { throw "Invalid seed record for $path" }
        if ($path -eq $battery) {
            # Generate an empty PAC2 file. A build must never read a saved game.
            $blank = [byte[]]::new(8206)
            [Text.Encoding]::ASCII.GetBytes('PAC2 BACKUP DATA').CopyTo($blank, 0)
            $inputPath = Join-Path $Run 'blank-fmpac.sram'
            [IO.File]::WriteAllBytes($inputPath, $blank)
        } else {
            $inputPath = Join-Path $seed $path
        }
        Copy-PayloadFile $inputPath ('assets/' + $path) $asset[1] $record[0].SHA256
    }
    $romData = [IO.File]::ReadAllBytes((Join-Path $Payload ('assets/' + $rom)))
    $saveData = [IO.File]::ReadAllBytes((Join-Path $Payload ('assets/' + $battery)))
    if ([Text.Encoding]::ASCII.GetString($romData,0,2) -cne 'AB' -or
        [Text.Encoding]::ASCII.GetString($romData,0x18,8) -cne 'PAC2OPLL' -or
        [Text.Encoding]::ASCII.GetString($saveData,0,16) -cne 'PAC2 BACKUP DATA') {
        throw 'Incompatible FM-PAC ROM or battery format.'
    }
    $records = @($assetManifest | Where-Object { $_.Path -ceq $database })
    if ($records.Count -ne 1 -or $records[0].Bytes -le 0 -or $records[0].Bytes -gt 16MB) {
        throw 'Invalid software database manifest entry.'
    }
    if (-not $WithoutSoftwareDatabase) {
        $sourceRecord = $records[0]
        Copy-PayloadFile (Join-Path $seed $database) ('assets/' + $database) $sourceRecord.Bytes $sourceRecord.SHA256
        $gpl = Join-Path $PSScriptRoot 'windows/notices/GPL-2.0.txt'
        Copy-PayloadFile $gpl 'notices/softwaredb-GPL-2.0.txt' (Get-Item -LiteralPath $gpl).Length '8177f97513213526df2cf6184d8ff986c675afb514d4e68a404010521b880643'
        $provenancePath = Join-Path $run 'softwaredb-source.txt'
        $provenance = @"
Optional user-supplied openMSX 21.0 software metadata
Preferred source form: assets/local/catalogs/softwaredb.xml (unchanged XML)
Bytes: $($sourceRecord.Bytes)
SHA256: $($sourceRecord.SHA256)
Upstream: https://github.com/openMSX/openMSX/tree/RELEASE_21_0
XML: https://github.com/openMSX/openMSX/blob/RELEASE_21_0/share/softwaredb.xml
License policy: https://github.com/openMSX/openMSX/blob/RELEASE_21_0/README
Full license: notices/softwaredb-GPL-2.0.txt (GNU GPL version 2)
License text source: https://github.com/openMSX/openMSX/blob/RELEASE_21_0/doc/GPL.txt
Copyright/credits: retained verbatim inside the XML, including Nicolas Beyaert,
BlueMSX Team, openMSX Team and Generation MSX contributors.
This separately supplied XML is data consumed by the independent Rust parser;
it is not included in MSX Studio's compiled CC0 metadata index.
"@
        [IO.File]::WriteAllText($provenancePath, $provenance, [Text.UTF8Encoding]::new($false))
        Copy-PayloadFile $provenancePath 'notices/softwaredb-source.txt' (Get-Item -LiteralPath $provenancePath).Length (Get-FileHash -LiteralPath $provenancePath -Algorithm SHA256).Hash
    }
    foreach ($notice in @(
        @('src/devices/cartridge/data/CC0-1.0.txt', 'notices/CC0-1.0.txt'),
        @('src/devices/cartridge/data/mame-msx.provenance', 'notices/mame-msx.provenance'),
        @('crates/msx-desktop/assets/branding/ATTRIBUTION.md', 'notices/branding-attribution.md')
    )) {
        $source = Join-Path $workspace $notice[0]
        Copy-PayloadFile $source $notice[1] (Get-Item -LiteralPath $source).Length (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash
    }
    $notices = Join-Path $PSScriptRoot 'windows/NOTICES.txt'
    Copy-PayloadFile $notices 'NOTICES.txt' (Get-Item -LiteralPath $notices).Length (Get-FileHash -LiteralPath $notices -Algorithm SHA256).Hash
    return $entries.ToArray()
}
