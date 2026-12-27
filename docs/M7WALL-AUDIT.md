# M7Wall audit — cherry-pick for HK Live Wallpaper (2026-12-27)

Source: https://github.com/aamir-dev7/M7Wall @ `c331a678`
(2026-12-26, v0.1.18). Audited read-only: SkillGuard offline +
manual inspection. **No cloned code was run, built or installed.**
No live-desktop test yet.

## Verdict

Cherry-pick the Windows architecture, do not fork wholesale.
M7Wall solves exactly HK's missing piece (Windows wallpaper layer)
with the same stack HK already uses (Rust + egui/eframe 0.38 +
wgpu), while HK is stronger where M7 is thin (vault, playlists,
rotation, GNOME). Remake = HK product, M7-informed Windows host.

## Safety / license

- **License: MIT** (© 2026 Minato Dev7). Commercial use, copy and
  modification allowed with copyright + permission notice retained.
  Adapted code carries attribution in-file and in
  `THIRD-PARTY-NOTICES.md`.
- **Third-party:** `THIRD-PARTY-NOTICES.txt` is 8,610 lines —
  bundled Rust deps (MIT/Apache-2.0/BSD/Zlib family; windows-rs,
  wgpu, eframe/egui, interprocess, tray-icon, wasapi, rustfft…).
  No GPL/LGPL found in the notices scan. Any dep HK adopts gets
  its own notice entry; we do not import their catalog content,
  brand assets or shader artwork without separate review.
- **SkillGuard offline: 28/100 BLOCK, 197 files, 16 findings** —
  expected for a full app, not a skill: CI `curl`+execute and
  `sudo apt` in GitHub workflows, README AppImage/deb install
  lines, Android keystore base64 decode in CI, HKCU Run-key
  persistence (their autostart — a feature, must be opt-in in HK).
  No exfiltration, secret-read or prompt-injection findings.
  BLOCK here = human review done (this file), not "malware".
- **Network surface (manual grep):** GitHub releases API (updater),
  Firestore + Vercel Blob (Discover catalog), Discord link.
  Telemetry module exists; README says diagnostics off by default.
  HK remake adopts **none** of catalog/updater/telemetry in phase 1.
- **Maturity risk:** repo created 2026-12-13, 64 commits, 45 stars,
  v0.1.18 in two weeks, 46 tests. Fast-moving single-author code —
  good ideas, verify every claim ourselves. Their perf numbers
  (0.0% CPU/GPU, 74 MB VRAM) are theirs, on their hardware/build;
  HK claims nothing until measured on hk-pc.

## Architecture — what they have that HK v1.0 lacks

| Area | M7Wall | HK v1.0 | Remake decision |
|---|---|---|---|
| Windows slot | 3 layouts: Raised Progman-child (24H2+), classic WorkerW, modified-OS fallback; `0x052C` ×3 variants + client-area-animation guard; Z-order watchdog `slot_healthy` | Classic WorkerW discovery only, `0x052C (0,0)`, attach = Unsupported stub | **Adopt** (`shell.rs`, done) |
| Windows video | Media Foundation `IMFMediaEngine` + DXGI device manager, D3D11 swapchain, `TransferVideoFrame`, WARP fallback, lite-GPU proxy transcode cache | GStreamer (Linux); nothing on Windows | **Adopt MF** (phase 2); skip proxy cache initially |
| Shaders | wgpu DX12/Vulkan/GL, HLSL passthrough via d3dcompiler_47 + WGSL, mouse/time/audio uniforms, 3 built-ins, arena sim | none | **Adopt wgpu+WGSL** cross-platform (phase 3); own shaders, GLSL Studies credit per-study |
| Pause/governor | Fullscreen + battery-saver hold, occlusion check, FPS step-down under GPU pressure, resume grace | Linux pause policy (fullscreen/battery sysfs) | **Adopt governor in hk-core** (done), Windows signals phase 2 |
| Multi-monitor | Per-monitor layers + assignments, span mode, mixed-DPI re-assert, audio on first layer only | Display enumeration, assignment persisted, no attach | **Adopt per-monitor layers**; cover-fit only, span optional later |
| Process model | Daemon (tray+engine) + Studio GUI, SID-scoped named-pipe IPC, Studio close leaves daemon | GUI + detached daemon (Linux), renderer process + crash breaker | **Keep HK model**, add SID pipe on Windows; renderer isolation stays |
| Library | Folder/catalog downloads, SHA-256 verified | **Vault copy-on-add, SHA-256 dedupe, playlists/shuffle/rotation, .hkvault** | **Keep HK** — stronger |
| Linux | wlr-layer-shell (Hyprland/Sway/KDE), X11 | **GNOME extension + GStreamer, verified** | **Keep HK** — M7 path doesn't work on GNOME |
| Extras | Discover catalog, auto-update, audio-reactive WASAPI, diagnostics | URL import, favorites, search | Skip catalog/updater/telemetry; audio-reactive maybe phase 4 |

Notable: their named-pipe code explicitly handles "Windows
Insider 26300 quirks" — same build family as hk-pc (26300.10251,
Win11HKTiny). Their modified-OS fallback is directly relevant to
a debloated Windows where `0x052C` may spawn nothing.

## What we will not do

- No wholesale fork/rebrand; HK branding, vault, cover-fit rule stay.
- No running their binaries/installer on hk-pc as "the test" —
  our code, our proof, Hesham's screen.
- No catalog/Firebase/updater/telemetry phone-home in phase 1.
- No live-desktop attach until instant-restore is proven offline
  and Hesham approves the watched test (see REMAKE-PLAN.md).
