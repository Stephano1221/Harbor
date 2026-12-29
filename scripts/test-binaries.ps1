#requires -Version 7.2
[CmdletBinding()]
param([string] $Version, [string] $TargetDirectory)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
if (-not $TargetDirectory) { $TargetDirectory = Join-Path $root 'target' }
$ctl = Join-Path $TargetDirectory 'release\harborctl.exe'
$desktop = Join-Path $TargetDirectory 'release\Harbor.exe'
if (-not $Version) { $Version = (& $ctl --version).Split(' ')[-1] }
$trial = Join-Path $TargetDirectory "qa\binaries-$([guid]::NewGuid().ToString('N').Substring(0,12))"
[void][IO.Directory]::CreateDirectory($trial)

function Get-FileDigest([string] $Path) {
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

# Check the import table directly so this also works without dumpbin on PATH.
function Test-PortableRuntime([string] $File) {
    $stream = [IO.File]::OpenRead($File)
    try {
        $pe = [System.Reflection.PortableExecutable.PEReader]::new($stream)
        try {
            if ($pe.PEHeaders.CoffHeader.Machine -ne 'Amd64') { throw "Expected x64 for $File" }
            $dir = $pe.PEHeaders.PEHeader.ImportTableDirectory
            $imports = $pe.GetSectionData($dir.RelativeVirtualAddress).GetReader(0, $dir.Size)
            # IMAGE_IMPORT_DESCRIPTOR has five 32-bit fields. The fourth
            # points to the zero-terminated DLL name. A zero entry ends it.
            $count = 0
            while ($imports.RemainingBytes -ge 20) {
                $imports.Offset += 12
                $nameRva = $imports.ReadInt32()
                $imports.Offset += 4
                if ($nameRva -eq 0) { break }
                $nameReader = $pe.GetSectionData($nameRva).GetReader()
                $dll = ''
                while (($byte = $nameReader.ReadByte()) -ne 0) { $dll += [char]$byte }
                if ($dll -match '^(vcruntime|msvcp|concrt)\d+.*\.dll$') {
                    Write-Warning "$File requires $dll on the target machine."
                }
                $count++
            }
            if (-not $count) { throw "Missing imports in $File" }
            Write-Host "Verified x64 runtime imports for $([IO.Path]::GetFileName($File))"
        } finally { $pe.Dispose() }
    } finally { $stream.Dispose() }
}

$manifest = Join-Path $root 'Cargo.toml'
$metadata = cargo metadata --manifest-path $manifest --format-version 1 --locked --offline --no-deps
if ($LASTEXITCODE) { throw 'Source workspace did not load' }
$packages = ($metadata | ConvertFrom-Json -AsHashtable -Depth 100).packages
if ($packages.Count -ne 4 -or @($packages | Where-Object { $_.version -cne $Version }).Count) {
    throw 'The source workspace and binary versions differ'
}
Test-PortableRuntime $ctl
Test-PortableRuntime $desktop
if ((& $ctl --version) -cne "harborctl $Version" -or
    (Get-Item -LiteralPath $desktop).VersionInfo.ProductVersion -cne $Version) {
    throw 'The desktop, CLI and binary versions differ'
}
Write-Host "Desktop, CLI and source versions match $Version"

# Read the CLI's output as UTF-8 regardless of the invoking console's code page.
function Get-HarborText {
    $previousEncoding = [Console]::OutputEncoding
    try {
        [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
        $output = & $ctl @args
        if ($LASTEXITCODE) { throw "harborctl $args failed with $output" }
        $output
    } finally {
        [Console]::OutputEncoding = $previousEncoding
    }
}
$reference = ((Get-HarborText options --markdown) -join "`n") + "`n"
$guide = [IO.File]::ReadAllText("$root\docs\OPTIONS.md", [Text.UTF8Encoding]::new($false, $true))
if ($guide.Replace("`r`n", "`n") -cne $reference) { throw 'Settings reference differs from the CLI' }
$state = Join-Path $trial 'profile'
$src = Join-Path $trial 'input'
$dst = Join-Path $trial 'copy'
$recovery = Join-Path $trial 'recovery'
foreach ($folder in "$src\Receipts", $recovery) { [void][IO.Directory]::CreateDirectory($folder) }
function Invoke-HarborTrial {
    Get-HarborText --home $state --json @args | ConvertFrom-Json -Depth 100
}

$receipt = 'Receipts\账单 2026.txt'
[IO.File]::WriteAllText("$src\$receipt", 'January')
[IO.File]::WriteAllText("$src\omit.tmp", 'excluded')
[IO.File]::WriteAllBytes("$src\blank", [byte[]]@())
$original = Get-FileDigest "$src\$receipt"
$null = Invoke-HarborTrial add Sample $src $dst --exclude '*.tmp'
$plan = Invoke-HarborTrial preview Sample
if ($plan.stats.copies -ne 2 -or (Test-Path -LiteralPath $dst)) { throw 'Preview changed the destination or omitted a file' }
$run = Invoke-HarborTrial run Sample
if ($run.stats.completed -ne 2 -or (Get-FileDigest "$dst\$receipt") -ne $original -or
    (Test-Path -LiteralPath "$dst\omit.tmp") -or -not (Test-Path -LiteralPath "$dst\blank")) {
    throw 'Initial backup did not match the selection'
}
if ((Invoke-HarborTrial run Sample).stats.completed -ne 0) { throw 'Redundant transfer' }
[IO.File]::WriteAllText("$src\$receipt", 'February')
$update = Invoke-HarborTrial run Sample
if ($update.stats.updates -ne 1 -or (Get-FileDigest "$dst\$receipt") -ne (Get-FileDigest "$src\$receipt")) {
    throw 'Updated copy does not match the source'
}
foreach ($cmd in 'verify','audit') {
    if ((Invoke-HarborTrial $cmd Sample).stats.verified -ne 2) { throw "$cmd missed a file" }
}
$versions = @(Invoke-HarborTrial versions Sample)
if ($versions.Count -ne 1 -or $versions[0].record -ne 'Stored') { throw 'Expected one recorded archive version' }
if ($versions[0].path.Replace('/', '\') -cne $receipt) { throw 'Archived Unicode filename changed' }
$null = Invoke-HarborTrial restore Sample $versions[0].key $recovery
if ((Get-FileDigest "$recovery\$receipt") -ne $original) { throw 'Restore digest mismatch' }

# An independent profile can read the same archive but has no copy of
# the original profile's proof. Refuse implicit recovery in that case.
$fresh = Join-Path $trial 'fresh-profile'
$outside = [IO.Directory]::CreateDirectory("$trial\separate-recovery").FullName
$job = Get-HarborText --home $state show Sample
$job | Set-Content -LiteralPath "$trial\sample.toml" -Encoding utf8
$null = & $ctl --home $fresh import "$trial\sample.toml"
if ($LASTEXITCODE) { throw 'Cannot import the test job' }
$null = & $ctl --home $fresh restore Sample $versions[0].key $outside 2> "$trial\missing-proof.txt"
if ($LASTEXITCODE -eq 0 -or (Test-Path -LiteralPath "$outside\$receipt")) {
    throw 'Unrecorded version restored without explicit selection'
}
$null = & $ctl --home $fresh restore Sample $versions[0].key $outside --allow-unrecorded
if ($LASTEXITCODE -or (Get-FileDigest "$outside\$receipt") -ne $original) {
    throw 'Explicit recovery from an independent profile failed'
}

# Only this test's generated copy is modified. Compare equal-length strings.
[IO.File]::WriteAllText("$dst\$receipt", 'Damaged!')
$bad = Get-FileDigest "$dst\$receipt"
$report = & $ctl --home $state --json audit Sample 2> "$trial\expected-error.txt"
if ($LASTEXITCODE -eq 0 -or ($report | ConvertFrom-Json).stats.differences -ne 1 -or
    (Get-FileDigest "$dst\$receipt") -ne $bad) { throw 'Audit failed to report damage without changing it' }
$issues = @(Invoke-HarborTrial history --kind issues --filter AMPL)
if ($issues.Count -ne 1 -or $issues[0].id -ne ($report | ConvertFrom-Json).id) {
    throw 'Filtered history did not match the failed audit'
}
Write-Host "Binary trial passed. Generated sample and results are under $trial"
