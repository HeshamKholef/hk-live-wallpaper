# HK Live Wallpaper — Phase 1 test build (run on hk-pc, watched)
# Builds hk-daemon, runs log-only proofs. Attaches NOTHING to the
# desktop, installs nothing, sets no autostart.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..\..\..")

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Host "cargo not found. Install Rust: https://rustup.rs (stable, MSVC toolchain)" -ForegroundColor Yellow
    exit 1
}

Write-Host "== Building hk-daemon (release) =="
cargo build -p hk-daemon --release
$exe = "target\release\hk-daemon.exe"
if (-not (Test-Path $exe)) { throw "build output missing: $exe" }

Write-Host "`n== --check (log-only slot/displays/wallpaper) =="
& $exe --check

Write-Host "`n== --surface-proof (hidden surface off-desktop) =="
& $exe --surface-proof

Write-Host "`n== --restore-proof (re-apply same static wallpaper, verify) =="
& $exe --restore-proof

Write-Host "`nAll Phase 1 proofs done. Desktop was not attached or changed."
Write-Host "Next: gated watched live test only on Hesham's go (TEST-CHECKLIST.md)."
