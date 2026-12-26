# Builds the one file wartales-mp ships: winmm.dll (Rust crate winmm\, msvc).
#
#   .\tools\build.ps1 [-Test | -WeaponSwap]
#
# Release: dist\winmm.dll, stripped, no packer, and proven free of the harness
# seam. -Test: the local co-op harness build (cargo feature harness) in
# dist-test\winmm.dll, for D:\WartalesTest only (tools\harness\setup.ps1);
# never ship it. -WeaponSwap: the standalone weapon-swap winmm.dll (cargo feature
# weaponswap, winmm\README-weaponswap.md) in dist-weaponswap\winmm.dll.

[CmdletBinding()]
param([switch]$Test, [switch]$WeaponSwap)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$crate = Join-Path $repo 'winmm'
if ($Test -and $WeaponSwap) { throw '-Test and -WeaponSwap do not combine' }
$out = Join-Path $repo $(if ($Test) { 'dist-test' } elseif ($WeaponSwap) { 'dist-weaponswap' } else { 'dist' })
$target = if ($Test) { 'target-test' } elseif ($WeaponSwap) { 'target-weaponswap' } else { 'target' }
$base = if ($env:CARGO_TARGET_DIR) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($env:CARGO_TARGET_DIR) } else { $crate }
$target = Join-Path $base $target

# Shown by the start-up splash and in wartales-mp.log (modver build stamp).
$env:WMP_VERSION = (Get-Content -LiteralPath (Join-Path $repo 'VERSION') -Raw).Trim()
if ($env:WMP_VERSION -notmatch '^[0-9A-Za-z.+-]+$') { throw "bad VERSION '$env:WMP_VERSION'" }
$env:WARTALES_MP_BUILD = (git -C $repo rev-parse --short=12 HEAD).Trim()

$cargo = @('build', '--release', '--manifest-path', (Join-Path $crate 'Cargo.toml'), '--target-dir', $target)
if ($Test) { $cargo += @('--features', 'harness') }
if ($WeaponSwap) { $cargo += @('--features', 'weaponswap') }
& cargo @cargo
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
$built = Join-Path $target 'release\winmm.dll'

# Require all harness markers in -Test and none in release (ASCII or UTF-16).
$latin = [Text.Encoding]::GetEncoding(28591)
$text = $latin.GetString([IO.File]::ReadAllBytes($built))
if ($text.Contains('WMP_PROFILER')) { throw "profiler leaked into $built" }
foreach ($m in 'WMP_TEST_SEAM', 'WARTALES_MP_TEST_INSTANCE', 'WARTALES_MP_TEST_SDR') {
    $hit = $text.Contains($m) -or $text.Contains(($m.ToCharArray() -join "`0"))
    if ($Test -and -not $hit) { throw "test build missing $m in $built" }
    if (-not $Test -and $hit) { throw "release build carries the harness seam ($m): $built" }
}

New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item -LiteralPath $built -Destination (Join-Path $out 'winmm.dll') -Force
$dll = Get-Item (Join-Path $out 'winmm.dll')
$sha = (Get-FileHash -LiteralPath $dll.FullName -Algorithm SHA256).Hash
Write-Host ("built {0}: {1} bytes, SHA256 {2}{3}" -f $dll.FullName, $dll.Length, $sha, $(if ($Test) { ' (TEST build: D:\WartalesTest only, never ship)' } else { '' }))
