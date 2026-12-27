#requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][object[]] $Packages,
    [Parameter(Mandatory)][string] $Destination
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# Keep a per-component inventory while storing identical license texts only once.
$inventory = [Text.StringBuilder]::new()
$fullTexts = [Collections.Generic.List[string]]::new()
$numbers = [Collections.Generic.Dictionary[string,int]]::new([StringComparer]::Ordinal)
function Add-NoticeText([string] $Body) {
    $normalized = $Body.Replace("`r`n", "`n").Trim()
    if (-not $normalized) { throw 'Empty third-party license' }
    if (-not $numbers.ContainsKey($normalized)) {
        $fullTexts.Add($normalized)
        $numbers.Add($normalized, $fullTexts.Count)
    }
    $numbers[$normalized]
}

$mit = [IO.File]::ReadAllText("$PSScriptRoot\licenses\MIT.txt")
$apache = [IO.File]::ReadAllText("$PSScriptRoot\licenses\Apache-2.0.txt")
$dependencies = @($Packages | Where-Object { $_.source } | Sort-Object name, version)
[void]$inventory.AppendLine('Harbor Backup | Third-party software')
[void]$inventory.AppendLine('This inventory includes build and test dependencies in the Windows Cargo graph.')
[void]$inventory.AppendLine('Numbers refer to the full texts below. Source packages retain their own terms.')
[void]$inventory.AppendLine('Rust standard library | https://github.com/rust-lang/rust | Apache-2.0 OR MIT')
[void]$inventory.AppendLine("  Apache-2.0 [$((Add-NoticeText $apache))]")
[void]$inventory.AppendLine('SQLite | https://sqlite.org/copyright.html | public domain')
[void]$inventory.AppendLine('WebView2 Loader | Microsoft Corporation | https://aka.ms/webview2')
[void]$inventory.AppendLine('The WebView2 Runtime is a separate prerequisite.')
foreach ($pkg in $dependencies) {
    $base = [IO.Path]::GetDirectoryName($pkg.manifest_path)
    [void]$inventory.AppendLine()
    [void]$inventory.AppendLine("$($pkg.name) $($pkg.version) | $($pkg.license)")
    if ($pkg.repository) { [void]$inventory.AppendLine("  $($pkg.repository)") }
    $texts = @([IO.Directory]::EnumerateFiles($base) | Where-Object {
        [IO.Path]::GetFileName($_) -match '^(LICEN[SC]E|COPYING|UNLICENSE|NOTICE)'
    })
    if ($pkg.name -eq 'ring') {
        $texts += [IO.Directory]::EnumerateFiles($base, 'LICENSE*', [IO.SearchOption]::AllDirectories)
    }
    if ($pkg.license_file) { $texts += [IO.Path]::GetFullPath($pkg.license_file, $base) }
    foreach ($path in $texts | Sort-Object -Unique) {
        $number = Add-NoticeText ([IO.File]::ReadAllText($path))
        $name = [IO.Path]::GetRelativePath($base, $path).Replace('\','/')
        [void]$inventory.AppendLine("  $name [$number]")
    }
    if ($texts.Count -gt 0) { continue }

    # Several workspaces publish only their SPDX metadata with individual crates.
    if ($pkg.license -match 'Apache-2\.0') {
        [void]$inventory.AppendLine("  Apache-2.0 [$((Add-NoticeText $apache))]")
    } elseif ($pkg.license -eq 'MIT') {
        $holder = switch -Wildcard ($pkg.name) {
            'sledgehammer_*' { 'Evan Almloff and contributors' }
            'webview2-com*'  { '2021 Bill Avery' }
            default { throw "Review the missing MIT notice for $($pkg.name)" }
        }
        $number = Add-NoticeText ($mit.Replace('<year> <copyright holders>', $holder))
        [void]$inventory.AppendLine("  MIT [$number]")
    } else {
        throw "Review the missing license for $($pkg.name)"
    }
}

for ($i = 0; $i -lt $fullTexts.Count; $i++) {
    [void]$inventory.AppendLine("`n==================== [$($i + 1)] ====================`n")
    [void]$inventory.AppendLine($fullTexts[$i])
}
[IO.File]::WriteAllText($Destination, $inventory.ToString(), [Text.UTF8Encoding]::new($false))
Write-Host "Prepared notices for $($dependencies.Count) Cargo packages."
