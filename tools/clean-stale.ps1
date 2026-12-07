# Deletes stale build output of the workspace's own crates (debug and release). Cargo never removes old test
# executables: every code change leaves a new `target\<profile>\build\<crate>\<hash>\out\*.exe` (+ .pdb) behind, which
# reached ~10 GB in one day (2026-12-07). Dependencies (windows-sys etc.) stay cached, so the next build only
# recompiles AppHub's own crates. Run after a finished change, or any time `target` grows.
# Usage: powershell -File tools/clean-stale.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
function Get-TargetSize { if (Test-Path target) { (Get-ChildItem target -Recurse -File -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum } else { 0 } }
$before = Get-TargetSize
$meta = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
$names = $meta.packages | ForEach-Object { $_.name }
foreach ($profile in 'dev', 'release') {
    $cargoArgs = @('clean', '--profile', $profile)
    foreach ($n in $names) { $cargoArgs += @('-p', $n) }
    # Cargo reports on stderr; Windows PowerShell 5.1 would turn that into an error under 'Stop'.
    $ErrorActionPreference = 'Continue'
    cmd /c "cargo $($cargoArgs -join ' ') 2>nul"
    if ($LASTEXITCODE -ne 0) { throw "cargo clean failed ($LASTEXITCODE)" }
    $ErrorActionPreference = 'Stop'
}
$after = Get-TargetSize
"freed {0:N0} MB (target {1:N0} MB -> {2:N0} MB), {3} crates" -f (($before - $after) / 1MB), ($before / 1MB), ($after / 1MB), $names.Count
