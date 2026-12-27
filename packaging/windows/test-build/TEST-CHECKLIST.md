# HK Live Wallpaper — watched Windows test checklist

## Ready state (Phase 1)
- [x] `hk-daemon --check` log-only: slot type, displays (device
      name + DPI), recorded static wallpaper. No `0x052C`, no attach.
- [x] `--surface-proof`: hidden surface create/destroy off-desktop.
- [x] `--restore-proof`: re-apply same static wallpaper + read-back.
- [x] Kill file: `%TEMP%\hk-live-wallpaper.stop` stops `--watch`.
- [x] Windows type-check green (`x86_64-pc-windows-msvc`).
- [x] Build + run proofs on hk-pc — PASS 2026-12-27 screenshot: Raised(WorkerW) 2560x1440, surface+restore PASS (`build-on-hk-pc.ps1`) — needs
      hk-pc reachable / Hesham watching. **This is the ready gate.**

## Gated live test (Phase 2, only on Hesham's explicit go)
1. Record current static wallpaper (daemon prints it).
2. Attach solid-color surface → screenshot: icons above, clickable.
3. Detach → static wallpaper back, screenshot = instant restore.
4. One video, cover-fit, mute; icons clickable; CPU/GPU noted.
5. Kill switch + Explorer restart recovery.
6. Any trouble: detach/restore first, debug after. No foreground
   fallback, ever. His screen is the proof.

Phase 2 live package: ~/workspace/HKLiveWallpaper-live-test.zip (--live-test 30, RUN-LIVE-TEST.bat, STOP.bat kill switch). Hesham go 2026-12-27 09:25 Cairo.
