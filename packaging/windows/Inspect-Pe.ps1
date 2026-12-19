# Bounded PE32+ inspection used before publishing Windows packages.
# Reads import names and resource IDs without loading or executing the image.
function Get-PeMetadata {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$Path,
        [ValidateSet('x64','arm64')][string]$Architecture = 'x64'
    )

    $bytes = [IO.File]::ReadAllBytes($Path)
    function Need([long]$Offset, [long]$Count) {
        if ($Offset -lt 0 -or $Count -lt 0 -or $Offset -gt $bytes.Length - $Count) {
            throw "Malformed PE range at $Offset ($Count bytes): $Path"
        }
    }
    function U16([long]$Offset) { Need $Offset 2; [BitConverter]::ToUInt16($bytes, [int]$Offset) }
    function U32([long]$Offset) { Need $Offset 4; [BitConverter]::ToUInt32($bytes, [int]$Offset) }
    function CString([long]$Offset) {
        $end = $Offset
        while ($end - $Offset -lt 256) {
            Need $end 1
            if ($bytes[$end] -eq 0) {
                return [Text.Encoding]::ASCII.GetString($bytes, [int]$Offset, [int]($end - $Offset))
            }
            $end++
        }
        throw "Unterminated PE import name: $Path"
    }
    if ((U16 0) -ne 0x5a4d) { throw "Missing MZ signature: $Path" }
    $pe = [long](U32 0x3c)
    $machine = if ($Architecture -eq 'arm64') { 0xaa64 } else { 0x8664 }
    if ((U32 $pe) -ne 0x4550 -or (U16 ($pe + 4)) -ne $machine) {
        throw "Expected $Architecture PE executable: $Path"
    }
    $count = U16 ($pe + 6)
    if ($count -gt 96) { throw "Excessive PE sections: $Path" }
    $optional = $pe + 24
    $optionalSize = U16 ($pe + 20)
    Need $optional $optionalSize
    if ((U16 $optional) -ne 0x20b -or $optionalSize -lt 240) {
        throw "Expected PE32+ optional header: $Path"
    }
    $headerSize = U32 ($optional + 60)
    $sectionTable = $optional + $optionalSize
    $sections = @()
    for ($i = 0; $i -lt $count; $i++) {
        $at = $sectionTable + $i * 40
        Need $at 40
        $sections += [pscustomobject]@{
            Rva = [long](U32 ($at + 12))
            Size = [long](U32 ($at + 16))
            Offset = [long](U32 ($at + 20))
        }
    }
    function RvaOffset([long]$Rva, [long]$Length = 1) {
        if ($Rva -lt $headerSize) { Need $Rva $Length; return $Rva }
        foreach ($section in $sections) {
            $delta = $Rva - $section.Rva
            if ($delta -ge 0 -and $delta -le $section.Size - $Length) {
                $fileOffset = $section.Offset + $delta
                Need $fileOffset $Length
                return $fileOffset
            }
        }
        throw "PE RVA is not backed by file data: $Rva ($Path)"
    }
    $imports = [Collections.Generic.List[string]]::new()
    foreach ($directory in @(1, 13)) {
        $rva = U32 ($optional + 112 + $directory * 8)
        $size = U32 ($optional + 116 + $directory * 8)
        if ($rva -eq 0) { continue }
        $stride = if ($directory -eq 1) { 20 } else { 32 }
        $nameOffset = if ($directory -eq 1) { 12 } else { 4 }
        $terminated = $false
        for ($i = 0; $i -lt [Math]::Min(2048, [Math]::Floor($size / $stride)); $i++) {
            $at = RvaOffset ($rva + $i * $stride) $stride
            $allZero = $true
            for ($j = 0; $j -lt $stride; $j += 4) {
                if ((U32 ($at + $j)) -ne 0) { $allZero = $false }
            }
            if ($allZero) { $terminated = $true; break }
            if ($directory -eq 13 -and ((U32 $at) -band 1) -eq 0) {
                throw "Unsupported absolute delay-import table: $Path"
            }
            $nameRva = U32 ($at + $nameOffset)
            $imports.Add((CString (RvaOffset $nameRva)))
        }
        if (-not $terminated) { throw "Unterminated PE import table: $Path" }
    }
    $resources = [Collections.Generic.List[int]]::new()
    $resourceRva = U32 ($optional + 112 + 2 * 8)
    if ($resourceRva -ne 0) {
        $root = RvaOffset $resourceRva 16
        $names = U16 ($root + 12)
        $ids = U16 ($root + 14)
        if ($names + $ids -gt 4096) { throw "Excessive resource entries: $Path" }
        for ($i = $names; $i -lt $names + $ids; $i++) {
            $entry = RvaOffset ($resourceRva + 16 + $i * 8) 8
            $id = U32 $entry
            if (($id -band 0x80000000L) -eq 0) { $resources.Add([int]$id) }
        }
    }
    [pscustomobject]@{
        Imports = @($imports | Sort-Object -Unique)
        ResourceIds = @($resources | Sort-Object -Unique)
        Version = [Diagnostics.FileVersionInfo]::GetVersionInfo($Path)
    }
}
