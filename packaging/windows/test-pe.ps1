# Offline tests for the publish-time PE inspector. All fixtures are synthetic.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'Inspect-Pe.ps1')
$scratchParent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
$scratch = Join-Path $scratchParent ('msx-pe-tests-' + [Guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $scratch
$marker = Join-Path $scratch 'OWNER.txt'
$identity = [Guid]::NewGuid().ToString('N')
[IO.File]::WriteAllText($marker, $identity)

function Fixture {
    $bytes = [byte[]]::new(0x800)
    function Set16([int]$Offset, [uint16]$Value) { [BitConverter]::GetBytes($Value).CopyTo($bytes, $Offset) }
    function Set32([int]$Offset, [uint32]$Value) { [BitConverter]::GetBytes($Value).CopyTo($bytes, $Offset) }
    Set16 0 0x5a4d
    Set32 0x3c 0x80
    Set32 0x80 0x4550
    Set16 0x84 0x8664
    Set16 0x86 1
    Set16 0x94 240
    Set16 0x98 0x20b
    Set32 0xd4 0x200
    Set32 0x108 0 # Export directory (unused)
    Set32 0x110 0x1000 # Import directory
    Set32 0x114 40
    Set32 0x118 0x1200 # Resource directory
    Set32 0x11c 40
    Set32 0x194 0x1000 # Section RVA
    Set32 0x198 0x600 # Section file size
    Set32 0x19c 0x200 # Section file offset
    Set32 0x20c 0x1100 # First import name; second descriptor remains zero
    [Text.Encoding]::ASCII.GetBytes('KERNEL32.dll').CopyTo($bytes, 0x300)
    Set16 0x40e 3
    Set32 0x410 3
    Set32 0x418 14
    Set32 0x420 16
    return ,$bytes
}
function Reject([string]$Name, [byte[]]$Bytes) {
    $path = Join-Path $scratch ($Name + '.exe')
    [IO.File]::WriteAllBytes($path, $Bytes)
    $rejected = $false
    try { $null = Get-PeMetadata -Path $path }
    catch { $rejected = $true }
    if (-not $rejected) { throw "Malformed fixture was accepted: $Name" }
}

try {
    $good = Fixture
    $path = Join-Path $scratch 'valid.exe'
    [IO.File]::WriteAllBytes($path, $good)
    $metadata = Get-PeMetadata -Path $path
    if ($metadata.Imports.Count -ne 1 -or $metadata.Imports[0] -ne 'KERNEL32.dll' -or
        ($metadata.ResourceIds -join ',') -ne '3,14,16') { throw 'Valid PE fixture was misread.' }
    $arm = Fixture
    [BitConverter]::GetBytes([uint16]0xaa64).CopyTo($arm, 0x84)
    [IO.File]::WriteAllBytes($path, $arm)
    $null = Get-PeMetadata -Path $path -Architecture arm64
    Reject 'arm64-as-x64' $arm
    Reject 'truncated' ([byte[]]$good[0..100])
    $bad = Fixture; $bad[0x84] = 0; Reject 'wrong-architecture' $bad
    $bad = Fixture
    [BitConverter]::GetBytes([uint32]20).CopyTo($bad, 0x114)
    Reject 'unterminated-import-table' $bad
    $bad = Fixture
    [BitConverter]::GetBytes([uint32]0x4000).CopyTo($bad, 0x20c)
    Reject 'unbacked-import-rva' $bad
    $bad = Fixture
    for ($i = 0x300; $i -lt 0x400; $i++) { $bad[$i] = 65 }
    Reject 'unterminated-import-name' $bad
    $bad = Fixture
    [BitConverter]::GetBytes([uint32]0x1300).CopyTo($bad, 0x170)
    [BitConverter]::GetBytes([uint32]64).CopyTo($bad, 0x174)
    [BitConverter]::GetBytes([uint32]0x1100).CopyTo($bad, 0x504)
    Reject 'absolute-delay-import' $bad
    Write-Output 'PE inspector: 9 passed (x64/ARM64 imports, resources and malformed boundaries).'
}
finally {
    # Delete only the unique directory this invocation created and still owns.
    $resolved = (Resolve-Path -LiteralPath $scratch).Path
    $expected = [IO.Path]::GetFullPath($scratch)
    if ($resolved -eq $expected -and
        [IO.Path]::GetDirectoryName($resolved) -eq $scratchParent.TrimEnd('\') -and
        -not ((Get-Item -LiteralPath $scratch -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -and
        [IO.File]::ReadAllText($marker) -eq $identity) {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
    else { throw 'Refusing cleanup: PE test directory ownership changed.' }
}
