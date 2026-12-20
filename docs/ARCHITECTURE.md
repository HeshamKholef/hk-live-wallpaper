# HK Live Wallpaper — Architecture

> Status: M1 core + M2 GUI complete; M3 renderer/supervisor + M4 GNOME
> extension implemented and headless-verified (2026-12-19), real-desktop
> visual verification pending. Windows host (M5) in progress. This document describes the design
> the code is being built to; where something is planned rather than
> implemented, it says so. Performance numbers are **targets**, not
> measurements or guarantees.

Made with ❤️ by [HotShells WSP](https://www.hotshells.net) ·
Charcoal `#17181c` · Orange `#F26522`

## Principles

1. **Native Rust only.** No Electron, Tauri, Node, Chromium, React or
   any web frontend in the product. (The GNOME Shell extension is
   GJS, because that is the only language GNOME Shell extensions can
   be written in — it is a thin host shim, not an app frontend.)
2. **Honesty over demos.** No placeholder success, no floating window
   presented as a wallpaper, no hardware-decode claim without
   verification on that GPU/driver.
3. **Renderer isolation.** Decoding untrusted media must never be able
   to take down the GUI — and on GNOME, must never be able to take
   down the shell. The renderer is a separate process with a
   crash-loop breaker.
4. **The vault owns the media.** Copy-on-add + SHA-256 dedupe means
   wallpapers survive the original file being moved or deleted, and
   identical media is stored exactly once.
5. **Respect the platform.** Wayland rules on Linux (the extension
   owns the background surface; the app never tries to position
   arbitrary windows), `WorkerW` on Windows.

## Crate diagram

```
                        ┌─────────────────────────────────────────┐
                        │                hk-gui                   │
                        │  egui / eframe desktop application      │
                        │  library, playlists, settings, preview  │
                        └───────────────┬─────────────────────────┘
                                        │ uses
                        ┌───────────────▼─────────────────────────┐
                        │               hk-core                   │
                        │  vault · SQLite index · SHA-256 dedupe  │
                        │  playlists · rotation · .hkvault I/O    │
                        │  shared types + WallpaperHost /         │
                        │  MediaRenderer traits                   │
                        └───────▲───────────────────▲─────────────┘
                                │ uses              │ uses
              ┌─────────────────┴──────┐   ┌────────┴────────────────┐
              │      hk-renderer       │   │   host implementations  │
              │  GStreamer pipeline    │   │                         │
              │  (feature = "gstreamer")│  │  hk-host-linux          │
              │  HW decode, loop,      │   │    └─ GNOME extension   │
              │  crop-to-fill, 30fps   │   │       (extension/, GJS) │
              └───────────┬────────────┘   │  hk-host-windows        │
                          │ frames/control │    └─ WorkerW           │
                          └───────────────▶│                         │
                                           └─────────────────────────┘
```

Dependency rules:

- `hk-core` depends on no GUI, no GStreamer and no platform host code.
  It must build and test on Linux and Windows identically.
- `hk-gui` depends on `hk-core` (and, through traits, on host/renderer
  implementations selected at build/run time).
- `hk-renderer` depends on `hk-core` types; GStreamer is behind the
  `gstreamer` Cargo feature so core/GUI builds never require it.
- Host crates depend on `hk-core` traits, never on `hk-gui`.

## Process model

Three roles, deliberately separated:

| Process | Role | Why separate |
|---|---|---|
| **GUI** (`hk-gui`) | Library management, playlists, settings, preview. Owns the vault via `hk-core`. | User-facing; must stay responsive and crash-free. |
| **Renderer** (`hk-renderer`, spawned/supervised) | Decodes the current wallpaper (image/GIF/video), loops, crops, caps frame rate, pauses on fullscreen/battery. | Media decoding is the crash- and resource-risky part. A renderer crash must fall back to the static wallpaper, not kill the desktop or the GUI. |
| **Host** (platform) | Places the rendered surface behind the icons: GNOME Shell extension actor on Linux, `WorkerW` child window on Windows. | Each platform has exactly one legitimate way to do this; isolating it keeps the rest portable. |

On GNOME the host lives *inside* `gnome-shell` (that is what an
extension is), which is precisely why decoding must **not** live
there: a GStreamer crash inside the shell process would take the
whole desktop session with it. The extension owns only the Clutter
actor and the D-Bus control surface; frames come from the renderer
process. See [`GNOME-INTEGRATION.md`](GNOME-INTEGRATION.md).

### Crash-loop breaker

The supervisor (GUI or a small daemon mode of the app) tracks renderer
exits. Policy (target design, M3):

- Restart with backoff (e.g. 1 s, 5 s, 30 s).
- After N failures within a window (e.g. 3 in 60 s), stop restarting,
  leave the static wallpaper visible, and surface the error in the GUI
  with the renderer's last log lines.
- A manual "apply" from the GUI resets the breaker.

## Core traits

Defined in `hk-core` (signatures are the design contract; exact Rust
types may gain fields as M1–M3 land, but the responsibilities are fixed):

```rust
/// A platform surface that can display a live wallpaper behind the
/// desktop icons. Implemented by hk-host-linux (via the GNOME
/// extension) and hk-host-windows (WorkerW).
pub trait WallpaperHost {
    /// Is this host usable in the current session?
    /// (e.g. extension present + enabled; WorkerW found)
    fn probe(&self) -> Result<HostCapabilities, HostError>;

    /// Attach the renderer output for `monitor` to the background layer.
    fn attach(&mut self, monitor: MonitorId, source: FrameSource)
        -> Result<(), HostError>;

    /// Remove the live surface, revealing the static wallpaper.
    fn detach(&mut self, monitor: MonitorId) -> Result<(), HostError>;

    /// Current monitors (geometry, scale, primary flag).
    fn monitors(&self) -> Vec<MonitorInfo>;
}

/// Decodes and presents media. Implemented by hk-renderer
/// (GStreamer feature) and by a still-image fallback renderer.
pub trait MediaRenderer {
    fn load(&mut self, item: &VaultItem, fit: FitMode) -> Result<(), RenderError>;
    fn play(&mut self) -> Result<(), RenderError>;
    fn pause(&mut self) -> Result<(), RenderError>;
    fn stop(&mut self) -> Result<(), RenderError>;
    /// Verified decode path for the current item, e.g. "nvdec",
    /// "vaapi", "software" — reported, never assumed.
    fn decode_path(&self) -> DecodePath;
}
```

`FitMode` includes crop-to-fill (scale to cover, centre-crop) as the
default. `FrameSource` abstracts how frames reach the host (shared
texture / PipeWire node / window handle, per platform) so the trait
does not leak platform details into `hk-core`.

## Vault layout

The vault is a directory owned by the app (exact base path follows
platform conventions: XDG data dir on Linux, `%APPDATA%` on Windows):

```
vault/
  vault.db            SQLite index (items, playlists, rotation state)
  media/
    ab/ab3f…e91.mp4   media files, named by SHA-256, sharded by prefix
    7c/7c01…44d.gif
  thumbs/
    ab3f…e91.jpg      generated thumbnails (M2, hash-keyed cache)
  tmp/                in-flight copies/imports (cleaned on startup)
```

Rules:

- **Copy-on-add:** adding media streams it into `tmp/`, hashes it
  (SHA-256) while copying, then atomically renames it into
  `media/<2-hex-prefix>/<sha256>.<ext>`. The original file is never
  referenced afterwards.
- **Dedupe:** if the hash already exists in the index, the copy is
  discarded and the existing item is reused. One physical file per
  unique content, however many playlists reference it.
- **Index:** SQLite (`vault.db`) holds item metadata (hash, kind,
  dimensions, duration, added-at, display name), playlists and their
  ordering, and rotation/shuffle state. The DB is rebuildable from
  `media/` + a manifest, but is the normal source of truth.
- **Deletion** is reference-aware: a media file is removed only when
  no playlist/item references its hash.

## `.hkvault` backup format

A `.hkvault` file is a plain **zip** archive, identical on Linux and
Windows:

```
backup.hkvault
  manifest.json
  media/
    ab3f…e91.mp4
    7c01…44d.gif
```

`manifest.json` (versioned; sketch):

```json
{
  "format": "hkvault",
  "version": 1,
  "created_by": "HK Live Wallpaper",
  "created_at": "2026-12-19T00:00:00Z",
  "items": [
    {
      "sha256": "ab3f…e91",
      "file": "media/ab3f…e91.mp4",
      "kind": "video",
      "display_name": "rain-loop.mp4",
      "width": 1920, "height": 1080, "duration_ms": 12000
    }
  ],
  "playlists": [
    { "name": "Evening", "items": ["ab3f…e91"], "shuffle": true,
      "rotate_seconds": 600 }
  ]
}
```

Restore rules:

- Every file's SHA-256 is **verified against the manifest** before it
  enters the vault; a mismatch aborts that item (and is reported),
  never silently imported.
- Items already in the vault (same hash) are skipped — restore is
  idempotent and merges rather than overwriting.
- Unknown future `version` values are rejected with a clear error,
  not best-effort parsed.
- Zip entries outside `manifest.json` + `media/` are ignored/rejected
  (no path traversal: entry names are validated, never trusted).

## Renderer IPC (implemented: stdin JSON lines + stdout health JSON)

The GUI/supervisor controls the renderer process over a local channel.
Direction of travel (to be finalised in M3; documented now so GUI and
renderer work can proceed against it):

- **Transport (as built):** supervisor↔renderer is stdin/stdout
  JSON lines (commands in, health/heartbeat out; EOF = shutdown so
  the renderer never outlives its supervisor). GUI↔extension is
  D-Bus — see `GNOME-INTEGRATION.md`. A socket transport can replace
  stdio later without changing message shapes.
- **Framing:** newline-delimited JSON messages, versioned with a
  `"v": 1` field. Simple, debuggable, no codegen.
- **Commands (GUI → renderer):** `load {hash, path, fit}`,
  `play`, `pause {reason}`, `resume`, `set_fps_cap {fps}`,
  `set_monitor {geometry, scale}`, `shutdown`.
- **Events (renderer → GUI):** `ready {decode_path, pipeline}`,
  `playing`, `paused {reason}`, `error {code, message}`,
  `heartbeat {fps, dropped}` (throttled, for diagnostics only).
- **Frames do not travel over this channel.** Pixel data moves via
  the platform frame path (PipeWire/DMA-BUF/texture on Linux, window
  surface on Windows); the socket carries control only.

## Performance targets (targets, not guarantees)

These are the budgets M3 will be measured against on real hardware.
Until then they are aspirations with a measurement plan, not claims:

| Metric | Target | How it will be verified |
|---|---|---|
| Frame rate | ≤ 30 fps cap, stable | Renderer heartbeat + compositor frame timing |
| Idle/paused CPU | ~0 % when paused (fullscreen/battery) | `top`/ETW sampling over 60 s |
| Playing CPU (HW decode) | Low single-digit % on a modern CPU | Per-GPU verification, M3 |
| Loop seam | No visible flash/restart at loop point | In-pipeline segment loop; frame capture at boundary |
| Memory | One decoded stream per monitor; no frame queue growth | RSS sampling over 10 min playback |
| Startup to first frame | < 1 s for local vault media | Timed apply from GUI |

Software decode will use more CPU; the GUI must say which decode path
is actually in use (`decode_path()` above) instead of implying
hardware acceleration.
