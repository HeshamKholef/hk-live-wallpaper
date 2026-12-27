# HK Live Wallpaper

> A native, lightweight live-wallpaper manager for Linux (GNOME) and Windows.
> Images, GIFs and video as your desktop background — behind your icons,
> in front of the static wallpaper, and nowhere near your panels.

![Status](https://img.shields.io/badge/status-v2.0.0%20Windows%20%2B%20Linux-green)
![License](https://img.shields.io/badge/license-MIT-blue)
![Rust](https://img.shields.io/badge/built%20with-Rust-dea584)

Brand colours: charcoal `#17181c`, orange `#F26522`.

![HK Live Wallpaper v2 running on Windows 11 — real screenshot](https://www.heshamkholef.com/uploads/optimized/hk-live-wallpaper-v2-20261227.webp)

*Real screenshot: HK Live Wallpaper v2 on Windows 11, video playing behind the desktop icons.*

## Platform status (2026-12-27)

- **Linux / GNOME Wayland: working perfect** — verified live on real
  hardware (GNOME 51, RTX 3060 NVDEC): video/photo cover-fit behind
  icons and panel, switching, daemon survives GUI close, login
  restore, still-frame fallback.
- **Windows: working** — verified live on Windows 11 (build 26300):
  video/photo cover-fit behind icons, tray, autostart opt-in,
  pause-on-fullscreen, instant restore. Setup wizard installer.
- **macOS: undecided.**

## Download (v2.0.0)

From [Releases](https://github.com/HeshamKholef/hk-live-wallpaper/releases):

- **Windows:** `HKLiveWallpaper-Setup-2.0.0.exe` — setup wizard
  (license agree, readme, install location, uninstaller), per-user,
  no admin. Unsigned, so SmartScreen may warn: More info → Run anyway.
- **Linux (Debian/Ubuntu, amd64):** `hk-live-wallpaper_2.0.0_amd64.deb`
  — `sudo apt install ./hk-live-wallpaper_2.0.0_amd64.deb`, log out/in,
  `gnome-extensions enable hk-live-wallpaper@hotshells.net`, open the app.
- `SHA256SUMS.txt` verifies both downloads.

---

## What this is — and what it is not

HK Live Wallpaper is a **native Rust application**. There is no Electron,
no Tauri, no Node, no Chromium, no React and no web frontend anywhere in
the product. The GUI is [egui/eframe](https://github.com/emilk/egui);
video decoding is [GStreamer](https://gstreamer.freedesktop.org/) behind
a Cargo feature; the desktop integration is done the way each platform
actually allows it:

- **Windows:** a renderer surface parented into the `WorkerW` window
  behind the desktop icons.
- **Linux / GNOME (Wayland):** a GNOME Shell extension that owns a
  Clutter actor in the shell's background group, fed by a separate
  renderer process. Mutter does **not** implement `wlr-layer-shell`, so
  `gtk4-layer-shell` cannot do this on GNOME — see
  [`docs/GNOME-INTEGRATION.md`](docs/GNOME-INTEGRATION.md) for the full,
  honest analysis.

We would rather ship nothing than ship a floating window pretending to
be a wallpaper. If a platform path is not verified on real hardware,
this README says so.

## Honest status

Milestones **M1 (core) and M2 (GUI) are done; M3 (renderer +
supervisor) and M4 (GNOME extension frame channel) are implemented
and proven offline** (2026-12-19): the full stack — supervisor →
renderer (NVDEC) → extension clone in the shell background group —
ran in a **headless GNOME Shell 51.0** session with a virtual
monitor (apply, seamless loop, playlist rotation, renderer-kill
breaker restart, still image, clean stop). The first real-desktop
watched test (2026-12-20) found three defects, all fixed in code
and awaiting retest: GTK4 GSK Vulkan segfault on NVIDIA (renderer
now defaults `GSK_RENDERER=gl`), wallpaper dying when the GUI
window closed (playback now owned by a detached `hk-gui --daemon`
with login-restore autostart; GUI is a client), and no way to
launch the app from Extension Manager (extension now ships
`prefs.js` with an Open button + status + toggles). Motion behind
panel/clock on the real desktop **was visually confirmed** by
Hesham (2026-12-20, small flicker). The retest then showed
green/black line corruption across the wallpaper: NV12 frames
from NVDEC into `gtk4paintablesink` corrupt under GSK GL on
NVIDIA/Wayland (geometry was already exact 2560x1440). The GTK
sink path now forces BGRA caps (videoconvert hands the paintable
a plain memory texture; NVDEC decode kept, 29.97 fps measured,
extra conversion CPU noted) — **visually confirmed perfect by
Hesham 2026-12-20 09:18, green lines gone**. Two more watched
defects fixed in code, awaiting retest: (1) native 2560x1440
29.97 fps video died exit 1 (qtdemux internal data stream error)
because caps demanded exactly `framerate=30/1` while videorate is
drop-only and cannot duplicate frames up to the cap — framerate
caps are now a `[0, cap]` range (cap is a maximum, not a target;
below-cap sources play at native rate); (2) bottom panel
(Dash to Panel) hid on Apply until a desktop click restacked —
renderer presented as a full-monitor toplevel and the extension
resized it before reparenting; renderer now presents small
(640x360, non-focusable), extension attaches on `map` (not
`connect_after`) and reparents into the background group before
resizing to monitor size. That panel fix regressed login
restore (2026-12-20 09:31, Hesham screenshot): after relogin the
city-rain source sat as a small 640x360 window top-left over the
static wallpaper and the clone did not paint, while logs claimed
offscreen success. Cause: the small-present window was
non-resizable, so GTK refused Mutter's monitor-size configure,
the buffer stayed 640x360 and Mutter reset the actor to that
onscreen geometry after attach; containers created at extension
enable can also end up below the login-created static background
actor. Fix: renderer window is resizable (still undecorated,
non-focusable, presents small), extension re-asserts the
offscreen monitor-size rect on allocation changes and settle
timers (120/600 ms), raises clone containers above the
background actor at attach/settle, queue_redraws clones, and
reports sourceRect/sourceOffscreen in GetStatus; daemon login
restore now waits for extension Ping (500 ms polls, 60 s cap)
before any apply/spawn instead of burning a failed attempt.
That fix was ALSO insufficient (2026-12-20 12:34 relogin,
Hesham screenshot, 2nd occurrence): small 640x360 rain top-left
over static Cairo while logs claimed verified offscreen
(parent=?). Mechanism changed per Hesham's direction — simplest
way: renderer window is monitor-sized from birth, pipeline feeds
native decoded size (BGRA, framerate cap range) and GtkPicture
content-fit=cover fills the window; no small-present, no Mutter
resize dance, no aspectratiocrop/videoscale exact-size caps on
the GTK path. Panel safety: supervisor calls AttachSource
BEFORE spawning the renderer and the extension reparents into
the background group synchronously on map. Extension v5 logs
the source parent chain. Visual verdict pending Hesham retest
(manual Apply + login restore).

Simplification (Hesham 2026-12-20 12:45, extension v6): audit of
proven apps (achu94 gnome-wallpaper-engine: player does cover
internally, window actor itself in the background group, clones
only for extra monitors; Hidamari: per-monitor player window,
cover in player) — adopted that mechanism and deleted our
complexity instead of adding layers. One standard cover-fit for
photo and video: fit options removed from GUI/settings/prefs/
schema/renderer (D-Bus arg kept, ignored), aspectratiocrop/
videoscale/exact caps deleted, offscreen-source + settle timers
+ geometry snap deleted (~340 lines). Source actor sits directly
in the background group at the monitor rect (no primary-monitor
clone — clone repaint tore lines on moving fish; captured frames
were pixel-clean with perfect 33.37 ms timing, so the pipeline
was never the cause). Buttons smaller, rectangular 8px curved
edges, no pills. Visual verdict pending Hesham retest. Nothing here is a finished
release yet. The table below
is the contract: "planned" means *not working today*.

| Area | Status | Notes |
|---|---|---|
| `hk-core` vault (copy-on-add, SHA-256 dedupe, SQLite index) | ✅ M1 done | 13 integration tests; see `docs/ROADMAP.md` |
| Playlists, shuffle, timed rotation | ✅ Done | Editor UI + live rotation engine in supervisor (headless-verified) |
| `.hkvault` backup / restore (cross-platform) | ✅ M1 done | Zip + `manifest.json`, SHA-256 verified, all-or-nothing import |
| `hk-gui` (egui/eframe) | ✅ M2 done | Gallery/playlist/preview/displays/performance/settings; Xvfb smoke-tested |
| Thumbnails (image / GIF / video poster frames) | ✅ M2 done | Hash-keyed cache, background generation, animated GIF preview |
| `hk-renderer` (GStreamer, feature-gated) | ✅ M3 done | Headless + GTK4 window sinks, stdin control IPC, heartbeat fps/decoder; NVDEC verified in-pipeline on RTX 3060 (nvh264dec/nvvp9dec) |
| Seamless in-pipeline loop, cover-fit, fps cap | ✅ Done | Segment-seek loop, 29.9–30.4 fps measured at 30 cap, crop caps 2560×1440 NV12; sink clock-sync explicit (fakesink defaults off) |
| Pause on fullscreen / battery, crash-loop breaker | ✅ M3 done | Extension fullscreen signal + sysfs battery; breaker 3-in-60s, backoff 1/5/30s, unit + headless kill-tested |
| GNOME Shell extension (`extension/`) | 🧪 M4 implemented | Renderer-window Clutter.Clone into background group + still file actor + prefs.js (Open app/status/toggles); headless GNOME 51 verified, real-desktop retest pending |
| Background daemon (`hk-gui --daemon`) | 🧪 Implemented | Owns supervisor/renderer; GUI close keeps wallpaper; single-instance socket; persisted assignment + XDG autostart login restore; headless proof, real-desktop retest pending |
| Windows `WorkerW` host | 📋 Planned (M5) | Crate scaffold exists; no verified desktop embedding yet |
| `.deb` package (Debian/Ubuntu) | 📋 Planned (M6) | Plan in `packaging/linux/` |
| Windows `.exe` installer | 📋 Planned (M6) | Plan in `packaging/windows/` |
| CI (Linux + Windows + extension syntax check) | ✅ In place | `.github/workflows/ci.yml` |

Legend: ✅ done · 🚧 in progress · 🧪 scaffold/prototype · 📋 planned.

## Features (target scope)

- **Vault:** adding media *copies* it into the app vault, so moving or
  deleting the original never breaks your wallpaper. Identical files
  are deduplicated by SHA-256 — the same video added twice is stored once.
- **Media:** still images, animated GIFs and video files.
- **Playlists:** ordered or shuffled playback with timed rotation.
- **Backup:** export/import a `.hkvault` archive (zip containing
  `manifest.json` + `media/`), portable between Linux and Windows,
  with every file's SHA-256 verified on restore.
- **Renderer:** GStreamer pipeline with hardware decode where the
  driver actually provides it (NVDEC on NVIDIA, VAAPI on Intel/AMD —
  verified, never assumed), seamless looping inside the pipeline
  (no restart flash), crop-to-fill per monitor, a 30 fps cap,
  automatic pause when a fullscreen app is running or on battery,
  and a crash-loop breaker that falls back to the static wallpaper
  instead of respawning forever.
- **Layering:** live wallpaper sits above the static wallpaper and
  below desktop icons and panels — on both platforms.

## Architecture at a glance

```
┌────────────┐   ┌────────────┐   ┌──────────────────┐
│  hk-gui    │──▶│  hk-core   │◀──│   hk-renderer    │
│ egui/eframe│   │ vault/SQLite│   │ GStreamer (feat) │
└────────────┘   └────────────┘   └────────┬─────────┘
                                           │ frames / control
                          ┌────────────────┴────────────────┐
                          │                                 │
                 ┌────────▼─────────┐             ┌─────────▼────────┐
                 │ hk-host-linux    │             │ hk-host-windows  │
                 │ + GNOME extension│             │ WorkerW          │
                 └──────────────────┘             └──────────────────┘
```

Full details: [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) ·
[`docs/ROADMAP.md`](docs/ROADMAP.md) ·
[`docs/GNOME-INTEGRATION.md`](docs/GNOME-INTEGRATION.md)

## Building from source

### 1. Rust toolchain (all platforms)

Install via [rustup](https://rustup.rs/):

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh   # Linux
# Windows: download and run rustup-init.exe from https://rustup.rs
rustup default stable
```

A C linker/toolchain is required: `build-essential` on Debian/Ubuntu,
the MSVC Build Tools on Windows.

### 2. System dependencies

**Linux (Debian/Ubuntu)** — GUI + core:

```sh
sudo apt update
sudo apt install build-essential pkg-config libsqlite3-dev \
  libxkbcommon-dev libwayland-dev libx11-dev libxcb1-dev \
  libgl1-mesa-dev libegl1-mesa-dev
```

**Linux, GStreamer renderer feature** (only needed for
`--features gstreamer` builds of `hk-renderer`):

```sh
sudo apt install libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev libgtk-4-dev gstreamer1.0-gtk4 \
  libgstreamer-plugins-bad1.0-dev gstreamer1.0-plugins-base \
  gstreamer1.0-plugins-good gstreamer1.0-plugins-bad \
  gstreamer1.0-libav gstreamer1.0-tools
# Hardware decode plugins, depending on GPU:
sudo apt install gstreamer1.0-vaapi      # Intel / AMD (VAAPI)
# NVIDIA NVDEC comes via the nvcodec plugin in plugins-bad + a working driver.
```

**Windows:** MSVC Build Tools + the
[GStreamer Windows runtime/development installers](https://gstreamer.freedesktop.org/download/#windows)
(MSVC 64-bit) if building the renderer feature; set
`GSTREAMER_1_0_ROOT_MSVC_X86_64` and add its `bin` directory to `PATH`
as the GStreamer installer documentation describes. `hk-core` and
`hk-host-windows` build without GStreamer.

### 3. Build & test

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check

# Renderer with GStreamer + GTK4 window (Linux):
cargo build --release -p hk-gui -p hk-renderer \
  --features hk-renderer/gtk4-window
```

### 4. GNOME extension (M4, watched test pending)

See [`extension/README.md`](extension/README.md). Short version:

```sh
gnome-extensions pack extension --extra-source=geometry.js \
  --out-dir=/tmp --force
gnome-extensions install --force /tmp/hk-live-wallpaper@hotshells.net.shell-extension.zip
# Log out and back in (Wayland), then:
gnome-extensions enable hk-live-wallpaper@hotshells.net
```

The extension clones the renderer window into the shell background
group (headless GNOME 51 verified; real-desktop visual test
pending — see the status table).

## Repository layout

```
crates/
  hk-core/           vault, SQLite, SHA-256, playlists, .hkvault
  hk-gui/            egui/eframe desktop app
  hk-renderer/       GStreamer renderer (feature-gated)
  hk-host-linux/     Linux host integration
  hk-host-windows/   Windows WorkerW host
extension/           GNOME Shell extension (M4 frame channel)
docs/                architecture, roadmap, GNOME integration spec
packaging/           .deb and .exe packaging plans
.github/workflows/   CI
```

## Contributing / honesty rules

- No placeholder success: a feature is "done" when it is demonstrated
  on the target platform, not when the code compiles.
- No floating-window fakes: if the surface is not really behind the
  icons, it is not a wallpaper yet, and we say so.
- Hardware decode is claimed per GPU/driver only after verification
  (method in `docs/ROADMAP.md`, M3).

## License

MIT — see [`LICENSE`](LICENSE). Copyright © HotShells WSP.

---

Made with ❤️ by **HotShells WSP** — https://www.hotshells.net

## v7 — Mabel mechanism review (2026-12-20)

Evaluated Mabel's architecture/pitfalls (GPL-2.0-or-later; mechanism
and ideas only, no code copied). Adopted: direct
playbin -> gtk4paintablesink pipeline with GraphicsOffload +
black background + `GDK_DEBUG=color-mgmt` (NVDEC DMA-BUF bypasses
the GSK texture path that corrupted NV12; measured on ZueS:
aquarium 23% vs 55% of one core, city-rain 20% vs 54%, BGRA
convert path; `--pipeline bgra` fallback kept), empty input
region, monitor-size minimum on the offload child (work-area
clamp), Gtk.init before Gst.init, frame-hold on switch,
compat adoption guards (hide_from_window_list, shown reapply,
focus clearing), disable_unredirect only while renderer is
topmost on primary, and still-frame fallback (middle frame as
GNOME wallpaper in one settings transaction; user wallpaper
restored on Stop/disable, kept on lock and after breaker trip
max 3 restarts/60s). Rejected/deferred: WaylandClient launch +
owns_window adoption (daemon ownership for X-survival/login
restore/breaker/stdin control conflicts with extension-disable
lifecycle; no proof launch route caused our failures) and DING
stacking guard (source actor in background group is already
below desktop icons). Visual verdict pending watched retest.

## v8 — freeze on window switch (2026-12-20)

Watched retest: login restore worked, motion froze the second
another window opened/switched (renderer alive, rendering=true,
not paused). Cause: v7 direct pipeline + GraphicsOffload
subsurface presentation stalls when focus leaves the reparented
background actor (Mabel's offload works on a real DESKTOP
toplevel; ours lives in the background group). Fix: default
pipeline back to BGRA convert + GSK-drawn picture (v6 path,
visually perfect), GraphicsOffload disabled unless the opt-in
direct pipeline is selected (`--pipeline direct` /
`HK_LIVE_PIPELINE_DIRECT=1`), plus a queue_draw frame-clock
keep-alive every tick. CPU cost honest: ~55% vs 23% of one core
(aquarium) until offload is proven in the background group.
Still-frame fallback, frame-hold, panel guard, daemon and
login restore unchanged. Extension v8. Visual verdict pending
watched retest (open/switch windows repeatedly).

## v9 — mechanism change: full Mabel adoption (2026-12-20)

v8 froze too (14:57 journal: restore, attach background group,
focus-clear x9, unredirect held then released, renderer alive).
Third occurrence of the same failure class — presentation
freezes on window open/switch while renderer reports
alive/rendering/not-paused. Per Hesham ("look see how the
others did it") the reparent architecture is deleted, not
patched. Extension now launches hk-renderer via
Meta.WaylandClient.new_subprocess (launcher.close() at once),
adopts the window via owns_window as a DESKTOP toplevel
(set_type/hide_from_window_list/stick/move_resize_frame/lower,
reapplied on shown), DING stacking guard (raised + Later before
SYNC_STACK), disable_unredirect only while topmost primary,
event-driven focus safeguard (no polling clear loop). Daemon
sends the assignment (ApplyVideo D-Bus); extension owns
renderer, stdin control, health lines and breaker (respawn max
3/60s, then still frame). Direct playbin->gtk4paintablesink +
GraphicsOffload + GDK_DEBUG=color-mgmt default again (~23% of
one core); BGRA fallback via --pipeline bgra /
HK_LIVE_PIPELINE_BGRA=1. Photo = GNOME wallpaper cover-fit.
Deleted: reparent/containers/clones/still actors, AttachSource,
daemon spawn/health/breaker code, queue_draw keep-alive.
Visual verdict pending watched retest.

**v9 visually PERFECT (2026-12-20 15:09, Hesham):** video/photo
problem fixed, works perfect on his desktop — DESKTOP-window
mechanism confirmed live.

## v10 — Add URL input fix (2026-12-20)

Add URL field showed a cursor but accepted no typing. Stable
TextEdit id + focus requested once on dialog open; Enter submits,
Esc cancels. Sibling text fields (playlist create/rename) given
stable ids too. Extension focus safeguard audited: renderer-only.

## v11 — Arabic tofu fix (2026-12-20)

Arabic keyboard input rendered as tofu boxes (egui default font
has no Arabic glyphs). GUI now loads a system Arabic font
(Noto Sans Arabic, SIL OFL-1.1; Kufi/DejaVu fallbacks) at
runtime and appends it as fallback to both font families —
app-wide (URL, search, playlist names), Latin unchanged, zero
binary size impact. Honest limit: egui does no Arabic
shaping/RTL reordering, so glyphs render unjoined; Latin URLs
are exact. Xvfb screenshot proof: `wallpaper خلفية مرحبا` in
search field, no tofu.

## v12 — Paste fix (2026-12-20)

Typing worked but Ctrl+V paste did nothing in any text field.
Cause: eframe was built with `default-features = false` and the
`clipboard` feature was never re-enabled, so no clipboard backend
(arboard) was compiled in. Fix: enable eframe `clipboard`
feature — pulls arboard + smithay-clipboard, and with the
existing `wayland` feature also arboard/wayland-data-control, so
Ctrl+V/C/X work on Wayland and X11 in Add URL, search and
playlist fields. Binary 18M -> 20M. Xvfb proof: type ->
Ctrl+A/C -> Delete -> Ctrl+V restores the exact text
(screenshot byte-identical to typed state).


---

<p align="center">Made with ❤️ by HotShells WSP · Website: https://www.hotshells.net</p>
