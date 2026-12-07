# Deletes stale build output of the workspace's own crates (debug and release). Cargo never removes old test
# executables: every code change leaves a new `target\<profile>\build\<crate>\<hash>\out\*.exe` (+ .pdb) behind, which
# reached ~10 GB in one day (2026-12-07). Dependencies (windows-sys etc.) stay cached, so the next build only
# recompiles AppHub's own crates. Run before the final build of a change (an exe that is open cannot be deleted).
# Usage: powershell -File tools/clean-stale.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"

# The package list must come from cargo itself: with an empty list, `cargo clean` would wipe the whole profile,
# dependencies included.
$metaJson = cmd /c "cargo metadata --format-version 1 --no-deps 2>nul"
if ($LASTEXITCODE -ne 0 -or -not $metaJson) { throw "cargo metadata failed (exit $LASTEXITCODE): nothing cleaned" }
$meta = $metaJson | ConvertFrom-Json
$names = @($meta.packages | ForEach-Object { $_.name })
if ($names.Count -eq 0) { throw 'cargo metadata listed no workspace packages: nothing cleaned' }
$target = $meta.target_directory

# Refuse while something from the target folder runs (its exe would be locked and the clean left half done).
$running = Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($target, [StringComparison]::OrdinalIgnoreCase) }
if ($running) {
    throw ("close these first (they run from {0}): {1}" -f $target, (($running | ForEach-Object { "$($_.Name) ($($_.Id))" }) -join ', '))
}

function Get-TargetSize { if (Test-Path $target) { (Get-ChildItem $target -Recurse -File -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum } else { 0 } }
$before = Get-TargetSize
$failed = @()
foreach ($prof in 'dev', 'release') {
    $cargoArgs = @('clean', '--profile', $prof)
    foreach ($n in $names) { $cargoArgs += @('-p', $n) }
    # Cargo reports on stderr: keep it visible (it says why a clean failed); Windows PowerShell 5.1 would turn it
    # into an error under 'Stop'.
    $ErrorActionPreference = 'Continue'
    cmd /c "cargo $($cargoArgs -join ' ') 2>&1"
    if ($LASTEXITCODE -ne 0) { $failed += "$prof (exit $LASTEXITCODE)" }
    $ErrorActionPreference = 'Stop'
}
$after = Get-TargetSize
"freed {0:N0} MB (target {1:N0} MB -> {2:N0} MB), {3} crates" -f (($before - $after) / 1MB), ($before / 1MB), ($after / 1MB), $names.Count
if ($failed) { throw ("cargo clean failed for: " + ($failed -join ', ')) }
