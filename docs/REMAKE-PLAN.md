# HK Live Wallpaper — remake plan (2026-12-27)

Hesham's call: remake HK Live Wallpaper adopting M7Wall's
architecture, own app better on **Linux + Windows**. Preserve HK
branding (charcoal `#17181c` / orange `#F26522`, Made with ❤️ by
HotShells WSP), the vault, and cover-fit always. MIT attribution
kept. Offline proof first, instant restore, no desktop breakage.

Audit: `docs/M7WALL-AUDIT.md`. This copy:
`~/workspace/hk-live-wallpaper-remake/` (from v1.0.0 source;
original untouched).

## Scope before any risky live test — read this first

**Not happening without Hesham's explicit go, in a watched session:**
attaching a surface to hk-pc's real desktop, changing autostart,
installing anything, replacing the current app. First live test =
one short watched run, static wallpaper recorded first, kill
switch in hand, instant restore demonstrated *before* any video
plays. His screen is the proof, not logs.

## Architecture (target)

```
hk-gui (egui Studio) ──IPC── hk-daemon (tray, engine, watchdog)
                               ├─ hk-core: vault · playlists · cover · governor
                               ├─ Windows: shell slot + MF video + wgpu shaders
                               └─ Linux: GNOME extension + GStreamer (unchanged, verified)
```

- Daemon owns playback; GUI close never kills wallpaper (both OSes).
- Renderer isolation + crash-loop breaker stay (HK rule).
- Windows IPC: SID-scoped named pipe (M7 pattern, Insider-26300 aware).
- One scaling rule everywhere: cover-fit (`hk-core::cover`).

## Phases

### Phase 0 — audit + foundations ✅ started 2026-12-27
- [x] M7Wall audit (SkillGuard + manual, MIT/third-party, no code run)
- [x] `hk-core::cover` — cover-fit math + tests
- [x] `hk-core::governor` — FPS governor + hold policy + tests
- [x] `hk-host-windows::shell` — 3-layout slot discovery/attach/
      watchdog, adapted with attribution
- [x] `hk-host-windows::restore` — static-wallpaper snapshot +
      instant restore (idempotent, Drop-safe)
- [x] Offline proof: `cargo test -p hk-core` green (vault +
      cover + governor); shell/restore type-check for
      `x86_64-pc-windows-msvc` via standalone harness (hk-core's
      bundled SQLite blocks full cross-check in the VM; full
      Windows build proof owed on hk-pc/CI)

### Phase 1 — Windows daemon skeleton (offline) ✅ code-complete 2026-12-27
- [x] `hk-daemon` binary: `--check` **log-only** (slot type via
  `desktop_slot()` only — no `0x052C`, attach nothing),
  `--surface-proof` (hidden surface off-desktop), `--restore-proof`
  (re-apply same static wallpaper + read-back verify), `--watch`
  + kill file `%TEMP%\hk-live-wallpaper.stop`. No `--attach` mode
  exists in Phase 1 (tested).
- [x] Display enumeration: MONITORINFOEXW device names +
  GetDpiForMonitor effective DPI.
- [x] `hk-core` vault feature-gated: daemon/host build without
  bundled SQLite C toolchain; `cargo check -p hk-daemon --target
  x86_64-pc-windows-msvc` green in VM; hk-core+hk-daemon tests green.
- [ ] Build + run proofs on hk-pc (`packaging/windows/test-build/
  build-on-hk-pc.ps1`) — hk-pc SSH refusing connections at packaging
  time; this run is the ready gate for the watched test.
- Tray icon + SID named-pipe IPC deferred to Phase 2 (not needed
  for log-only proof); capabilities honest (`behind_icons: false`).

### Phase 2 — Windows video (first live test, gated)
- Media Foundation engine: DXGI device manager, D3D11 swapchain
  on the shell surface, cover-crop via `hk-core::cover`, loop,
  mute/volume, WARP fallback, governor hold signals (fullscreen
  foreground + battery saver), occlusion pause.
- Per-monitor layers from vault assignments; audio first layer only.
- **Live gate:** Hesham approves; watched; restore demonstrated
  first (attach solid-color surface → detach → static back);
  then one video, cover-fit, icons clickable above it; kill
  switch + Explorer-restart recovery; screenshot = proof.
- Lite-GPU proxy transcode only if measured need (RTX 3060 first).

### Phase 3 — shaders (both OSes)
- wgpu stage (DX12/Vulkan/GL on Windows, Vulkan/GL on Linux),
  WGSL only (portable; no HLSL passthrough), validated source,
  uniforms: time, resolution, mouse, optional audio bands.
- Built-ins: HK originals (GLSL Studies index, per-study credit);
  user shader files with size/validation caps; invalid shader
  never replaces the active wallpaper.
- GNOME: shader frames through existing extension channel.

### Phase 4 — polish / release
- Autostart opt-in (HKCU Run), installer (per-user, no admin),
  SmartScreen honesty (unsigned until signing sorted), settings
  migration from v1.0 vault, README/platform status truthful.
- Optional later: audio-reactive, span mode, catalog — only if
  Hesham asks; no telemetry/updater phone-home by default.

## Instant-restore contract (every phase)

1. Capture static wallpaper before first attach (`restore.rs`).
2. Surface is a child window: destroy = static wallpaper back.
3. Detach re-applies recorded path + broadcast repaint.
4. Watchdog `slot_healthy` false → re-attach once → restore + stop.
5. Crash-loop breaker: 3 failures/60 s → restore, stay stopped,
   error in GUI. Never a foreground floating fallback.
6. Kill switch (hotkey + file) works even if GUI is closed.

## Risks

- Explorer layout differs on Win11HKTiny/26300 → log-only Phase 1
  answers this before any attach.
- MF codec gaps (HEVC/AV1 extensions) → report actual decoder,
  graceful placeholder, GStreamer remains Linux path.
- GPU driver TDR history on hk-pc (0x116, 2026-12-27) → governor
  + HAGS-off already applied; video decode path measured, not assumed.
- M7Wall is 2 weeks old → adopt architecture, re-verify everything.

## Live test log
- v1–v3 solid orange: frame visible=true, z-order DefView > Frame >
  WorkerW, restore PASS, but orange INVISIBLE on hk-pc (26300).
  Conclusion: GDI paint under Progman does not composite; M7 uses
  NOREDIRECTIONBITMAP + D3D11 swapchain. GDI test retired.
- v4 video test (2026-12-27): MF decode + D3D11 swapchain
  (`video.rs`, M7-adapted), first sorted video in
  `E:\HKMedia\LiveWallpaper`, muted/loop/cover-fit, 60s,
  Raised attach + `--inside` WorkerW variant, restore on exit.
  Package `HKLiveWallpaper-video-test-v4.zip`. Awaiting Hesham screen.
- v4 WORKED on Hesham's screen (2026-12-27): fish-tank video behind
  icons, restore clean. Phase 2 live gate PASSED.
- Full Windows app (2026-12-27): `hk-daemon --app` (default GUI)
  native Win32 GUI library (default `E:\HKMedia\LiveWallpaper`,
  Browse/Refresh), Play/Stop/Next, double-click play, tray icon +
  menu (Open/Play/Next/Stop/Exit), close hides to tray, autostart
  opt-in HKCU Run `--autostart-play`, pause-on-fullscreen hold-frame,
  config `%APPDATA%\HKLiveWallpaper\config.txt`, instant restore.
  Installer package `HKLiveWallpaper-app-test.zip` (per-user install
  bat + shortcuts + uninstaller). GUI-subsystem exe cross-compiled
  zigbuild, tests green. Awaiting Hesham GUI test screenshot.

## v2 (2026-12-27) — pretty GUI + screenshot/restore fixes
- Dark HK GUI: thumbnail card grid (shell thumbnails, lazy), LIVE badge,
  owner-draw rounded-rectangle buttons, dark title bar, scroll, resize.
- Screenshot crash root cause: Present errors beyond occluded/still-drawing
  were fatal + unconditional z-order SetWindowPos churn. Now typed
  VideoFault classifier absorbs occlusion/snip overlay, device-lost
  recreates playback, ensure_zorder is a no-op when already correct,
  fullscreen pause excludes Snipping Tool + debounced, panic guard + logs
  (%APPDATA%\HKLiveWallpaper\app.log, crash.log).
- Restore: original static wallpaper file copied to
  original-wallpaper-backup.* + persisted state; crash -> next launch
  auto-restores true original. Clean stop clears state.
- Installer clean-replaces old app-test install (kill, old dir, Desktop+
  Start shortcuts, autostart removed+verified), keeps E:\HKMedia\LiveWallpaper
  and config. Package: ~/workspace/HKLiveWallpaper-v2.zip
  exe sha256 fd6eccfb2ef0554c5c9055762b8c71abb0b8d25fe2b5ca9f4332efcd37d6151a
- Owed: Hesham watched test (GUI screenshot, Win+Shift+S while playing,
  Stop restore, shortcut check).

- v4 (2026-12-27): GDI GUI replaced with egui/eframe studio-style
  dark gallery (glow renderer, M7Wall style adapted with MIT
  credit, HK palette). Engine/tray moved to own thread; thumbnails
  via shell factory on worker thread -> RGBA textures; rfd browse.
  Package: HKLiveWallpaper-v4.zip (clean-replace installer).
  GUI not verified until Hesham sees it on hk-pc.
