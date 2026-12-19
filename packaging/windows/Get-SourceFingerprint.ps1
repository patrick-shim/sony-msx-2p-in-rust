function Get-SourceFingerprint([string]$Workspace) {
    $paths = [Collections.Generic.List[string]]::new()
    foreach ($directory in @('src','crates','tests','packaging/windows','packaging/seed')) {
        foreach ($file in Get-ChildItem -LiteralPath (Join-Path $Workspace $directory) -Recurse -File) {
            if ($directory -eq 'packaging/seed' -or $file.Extension -in @('.rs','.wgsl','.toml','.lock','.png','.ico','.bin','.strings','.provenance','.ps1','.iss','.template','.txt','.md')) {
                $paths.Add($file.FullName.Substring($Workspace.Length).TrimStart('\').Replace('\','/'))
            }
        }
    }
    $paths.Add('Cargo.toml'); $paths.Add('Cargo.lock'); $paths.Add('packaging/Copy-ReleaseResources.ps1'); $paths.Add('packaging/Get-RunnerTarget.ps1')
    $paths.Sort([StringComparer]::Ordinal)
    $rows = foreach ($relative in $paths) {
        $relative + "`0" + (Get-FileHash -LiteralPath (Join-Path $Workspace $relative) -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    $algorithm = [Security.Cryptography.SHA256]::Create()
    try {
        return [BitConverter]::ToString($algorithm.ComputeHash([Text.Encoding]::UTF8.GetBytes(($rows -join "`n")))).Replace('-','').ToLowerInvariant()
    }
    finally { $algorithm.Dispose() }
}
