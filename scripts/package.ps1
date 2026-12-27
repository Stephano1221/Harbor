#requires -Version 7.2
[CmdletBinding()]
param([switch] $Offline)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'This package targets Windows x64.' }
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$target = 'x86_64-pc-windows-msvc'
$hostLine = rustc -vV | Select-String '^host: '
if ("$hostLine" -ne "host: $target") { throw "Use the $target Rust host." }
$utf8 = [Text.UTF8Encoding]::new($false)

function New-ReleaseZip {
    param([string] $Path, [string] $Prefix, [System.Collections.IDictionary] $Files)
    # Record an explicit allowlist. Never recursively package the build output
    # or an existing distribution, either of which might have a user profile.
    $temp = "$Path.$([guid]::NewGuid().ToString('N')).tmp"
    $zip = [IO.Compression.ZipFile]::Open($temp, [IO.Compression.ZipArchiveMode]::Create)
    try {
        foreach ($name in $Files.Keys | Sort-Object -CaseSensitive) {
            $pathOnDisk = $Files[$name]
            if ([IO.File]::GetAttributes($pathOnDisk).HasFlag([IO.FileAttributes]::ReparsePoint)) {
                throw "Refusing to package a link at $pathOnDisk"
            }
            $entry = $zip.CreateEntry("$Prefix/$name", [IO.Compression.CompressionLevel]::Optimal)
            $entry.LastWriteTime = [DateTimeOffset]::new(2000,1,1,0,0,0,[TimeSpan]::Zero)
            $file = [IO.File]::OpenRead($pathOnDisk)
            try {
                $stream = $entry.Open()
                try { $file.CopyTo($stream) } finally { $stream.Dispose() }
            } finally { $file.Dispose() }
        }
    } finally { $zip.Dispose() }
    [IO.File]::Move($temp, $Path, $true)
}

function Add-SourceFile([System.Collections.IDictionary] $Manifest, [string] $File) {
    $full = [IO.Path]::GetFullPath($File, $root)
    $name = [IO.Path]::GetRelativePath($root, $full).Replace('\','/')
    if ($name.StartsWith('../') -or [IO.Path]::IsPathRooted($name) -or -not [IO.File]::Exists($full)) {
        throw "Invalid package input $File"
    }
    $Manifest[$name] = $full
}

$previousEncoding = [Console]::OutputEncoding
Push-Location -LiteralPath $root
try {
    # Rust and Cargo emit UTF-8 even when the Windows console uses an OEM
    # code page. Decode their output before writing docs and reading JSON.
    [Console]::OutputEncoding = $utf8
    $locked = @('--locked')
    if ($Offline) { $locked += '--offline' }
    # Compile the applications with a static MSVC runtime. An explicit
    # target keeps this option out of host-side build tools and proc macros.
    $flags = "target.$target.rustflags=['-C','target-feature=+crt-static']"
    cargo build --release --workspace --target $target --config $flags @locked
    if ($LASTEXITCODE) { throw 'Release build failed' }
    $raw = cargo metadata --format-version 1 --filter-platform $target @locked
    if ($LASTEXITCODE) { throw 'Cargo metadata failed' }
    $meta = $raw | ConvertFrom-Json -AsHashtable -Depth 100
    $cli = @($meta.packages | Where-Object { $_.name -eq 'harborctl' -and -not $_.source })
    if ($cli.Count -ne 1) { throw 'Missing CLI workspace member' }
    $version = $cli[0].version
    $release = Join-Path $meta.target_directory "$target\release"
    $dist = Join-Path $root 'dist'
    $portable = Join-Path $dist 'Harbor'
    foreach ($folder in $dist, $portable, "$portable\docs") {
        if ([IO.Directory]::CreateDirectory($folder).Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
            throw "Refusing to package into a redirected folder $folder"
        }
    }

    $ctl = Join-Path $release 'harborctl.exe'
    $options = & $ctl options --markdown
    if ($LASTEXITCODE) { throw 'Cannot generate the settings reference' }
    [IO.File]::WriteAllText("$root\docs\OPTIONS.md", ($options -join "`n") + "`n", $utf8)
    $inputs = [ordered]@{}
    foreach ($doc in 'README.md','docs/GUIDE.md','docs/OPTIONS.md','docs/WINDOWS.md',
                       'docs/FEATURES.md','docs/ARCHITECTURE.md','docs/VALIDATION.md') {
        Add-SourceFile $inputs $doc
    }
    $bundle = [ordered]@{}
    foreach ($name in 'Harbor.exe','harborctl.exe') {
        $bundle[$name] = Join-Path $release $name
    }
    foreach ($name in $inputs.Keys) { $bundle[$name] = $inputs[$name] }
    $notice = Join-Path $meta.target_directory 'THIRD-PARTY-NOTICES.txt'
    & "$PSScriptRoot\notices.ps1" -Packages $meta.packages -Destination $notice
    $bundle['THIRD-PARTY-NOTICES.txt'] = $notice

    foreach ($name in $bundle.Keys) {
        $out = Join-Path $portable $name
        if ([IO.File]::Exists($out) -and [IO.File]::GetAttributes($out).HasFlag([IO.FileAttributes]::ReparsePoint)) {
            throw "Refusing to replace a link at $out"
        }
        $temp = "$out.$([guid]::NewGuid().ToString('N')).tmp"
        [IO.File]::Copy($bundle[$name], $temp, $false)
        [IO.File]::Move($temp, $out, $true)
    }
    foreach ($file in 'Cargo.toml','Cargo.lock','.gitignore','scripts/package.ps1',
                         'scripts/notices.ps1','scripts/test-package.ps1','scripts/test-shortcuts.mjs',
                         'scripts/licenses/Apache-2.0.txt','scripts/licenses/MIT.txt') {
        Add-SourceFile $inputs $file
    }
    foreach ($file in Get-ChildItem -File -Recurse -LiteralPath "$root\crates") {
        if ($file.Name -eq 'Cargo.toml' -or $file.Extension -in '.rs','.css','.js','.svg','.sql') {
            Add-SourceFile $inputs $file.FullName
        }
    }

    $winZip = "Harbor-$version-windows-x64.zip"
    $srcZip = "Harbor-$version-source.zip"
    New-ReleaseZip "$dist\$winZip" 'Harbor' $bundle
    New-ReleaseZip "$dist\$srcZip" "Harbor-$version-source" $inputs
    $sums = foreach ($name in $winZip, $srcZip, 'Harbor/Harbor.exe', 'Harbor/harborctl.exe') {
        $hash = (Get-FileHash -LiteralPath (Join-Path $dist $name) -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $name"
    }
    [IO.File]::WriteAllLines("$dist\SHA256SUMS.txt", [string[]]$sums, $utf8)
    $digest = & $ctl hash "$dist\$winZip"
    if ($LASTEXITCODE -or $digest -notmatch '^[0-9a-f]{64}$') { throw 'Package digest failed' }
    [IO.File]::WriteAllText("$dist\$winZip.blake3", "$digest  $winZip`n", $utf8)
    Write-Host "Created $dist\$winZip and $dist\$srcZip"
    & "$PSScriptRoot\test-package.ps1" -Version $version -TargetDirectory $meta.target_directory
} finally {
    Pop-Location
    [Console]::OutputEncoding = $previousEncoding
}
