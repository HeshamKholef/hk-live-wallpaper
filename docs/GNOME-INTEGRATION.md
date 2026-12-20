# GNOME Integration — Research & M4 Specification

> **Purpose.** This is the M4 spec for HK Live Wallpaper on GNOME.
> Accuracy beats optimism: every claim below is marked **supported**,
> **unsupported**, or **unverified — needs on-device testing**.
> Nothing in this document should be read as "it works" until the
> corresponding acceptance test in `ROADMAP.md` (M4) has been run on a
> real GNOME Wayland session.
>
> Researched December 2026 against GNOME 45–50 documentation and
> known live-wallpaper extensions. **Update 2026-12-19:** M4 is
> implemented (option A clone + option D stills) and verified in a
> headless GNOME Shell 51.0 session (virtual monitor): enable,
> D-Bus, clone placement, rotation, breaker restart, still, stop.
> Real-desktop visual verification is still pending, so no
> support claim yet for 51 or any other version.
>
> Live evidence that shaped the implementation: a reference
> extension spawning mpv via `Meta.WaylandClient.new_subprocess`
> on GNOME 51.0 left only its static thumbnail (renderer died
> silently). We therefore do **not** use WaylandClient spawning;
> the Rust supervisor owns the renderer process, logs its death
> reason, and the extension only clones its window actor.
> `GetStatus.waylandClientAvailable` reports the API's presence
> for diagnostics only.
>
> GNOME 51 specifics found by headless testing: `import Cairo
> from 'cairo'` (not `gi://Cairo`); `MetaWindow.set_input_region`
> does not exist; `Clutter.Image` is not constructible (stills use
> `St.Icon`); single-out-arg D-Bus methods return the bare value,
> not a one-element array.

Made with ❤️ by [HotShells WSP](https://www.hotshells.net)

---

## 1. The constraint that decides everything

On Wayland, a regular client **cannot** position its windows at
screen coordinates, keep a window below/above others at will, or
claim a desktop/background layer. `xdg-shell` deliberately does not
offer this. The protocol that does — **`wlr-layer-shell`**
(`zwlr_layer_shell_v1`, with `background`/`bottom`/`top`/`overlay`
layers) — is implemented by wlroots compositors, KDE KWin and COSMIC,
but **Mutter (GNOME) does not implement it, by deliberate and durable
decision** (the upstream requests, mutter#973 / gnome-shell#1141,
were closed in 2019 and remain closed). Consequences:

| Approach | On GNOME/Mutter Wayland | Verdict |
|---|---|---|
| `wlr-layer-shell` client | Protocol not advertised; surface creation fails | ❌ Unsupported |
| `gtk4-layer-shell` | It is a wrapper over `wlr-layer-shell`; same failure ("compositor does not support the Layer Shell protocol") | ❌ Unsupported on GNOME (fine on KDE/wlroots — a possible future non-GNOME Linux path, out of M4 scope) |
| Normal GTK/egui window, "keep below", fullscreen, skip-taskbar hints | Wayland clients cannot enforce stacking/position; hints are advisory or absent | ❌ Not a wallpaper; shipping this would be the floating-window fake this project forbids |
| X11/XWayland tricks (`_NET_WM_WINDOW_TYPE_DESKTOP`, root pixmap) | Do not apply to a native Wayland session; XWayland windows are still ordinary clients to Mutter | ❌ Unsupported for our target |
| **GNOME Shell extension owning a Clutter actor in the shell's background group** | Extensions run *inside* `gnome-shell` and can add actors to the shell's scene graph | ✅ **The only viable route** — and the one every known GNOME live-wallpaper project uses |

**Therefore:** on GNOME, the extension owns the surface. The Rust app
and renderer are separate processes that *feed* and *control* that
surface. There is no design in which the Rust binary alone places a
wallpaper on GNOME Wayland, and we will not pretend otherwise.

### What is NOT a public API

- `Meta.WaylandClient` lets the *shell/compositor* spawn and manage a
  Wayland client it launched itself (used e.g. for some shell-owned
  helpers). It is **not** a supported mechanism for an arbitrary
  third-party app to have its window reparented into the background
  layer, and relying on it for that is unsupported. We do not plan to.
- `Main.layoutManager._backgroundGroup`, `Main.layoutManager._bgManagers`
  and friends are **private shell internals** (underscore-prefixed JS
  fields), not a stable public API. They are, however, what real
  extensions use today (see §3), so M4 uses them defensively:
  feature-check, guard, log, and fail soft to the static wallpaper.
- `Meta.BackgroundActor` / `Meta.BackgroundGroup` are Mutter types
  exposed to extensions via GObject introspection (`gi://Meta`).
  They render the *static* background (image/colour/gradient from
  GSettings). They are useful for understanding the layering and for
  blur-style effects; they do not play video.

## 2. Extension platform facts (GNOME 45+)

Verified against the official GJS guide (gjs.guide):

- **ESM modules since GNOME 45.** `extension.js` uses standard
  `import` declarations: GI libraries via `gi://` (e.g.
  `import Clutter from 'gi://Clutter';`), shell modules via
  `resource:///org/gnome/shell/...`, own files via relative paths.
  The legacy `imports.*` system is gone for our target range.
- **Base class:** `extension.js` must default-export a subclass of
  `Extension` from
  `resource:///org/gnome/shell/extensions/extension.js`, implementing
  `enable()` and `disable()`. Everything created/connected in
  `enable()` must be undone in `disable()`; do not create GObjects or
  connect signals in the constructor. `this.metadata` and
  `this.getSettings()` come from the base class.
- **`metadata.json`** required fields: `uuid`, `name`, `description`,
  `shell-version` (array of strings). The install directory name must
  equal the `uuid`. Optional but used by us: `url`, `settings-schema`
  (GSettings schema id), `gettext-domain` if/when translations land.
  `shell-version` is a *claim*: listing a version we have not tested
  is how users get broken desktops, hence the "51 unverified" note.
- **GSettings:** schema XML in `schemas/`, named after the schema id
  (`net.hotshells.hk-live-wallpaper.gschema.xml`), compiled with
  `glib-compile-schemas` (or by `gnome-extensions pack`, which picks
  up `schemas/` automatically). The id must match `settings-schema`
  in `metadata.json`; `this.getSettings()` then works without manual
  schema-source plumbing.
- **Toolkit split:** `extension.js` runs in the shell — Clutter/St/
  Meta/Shell are available; **never import Gtk/Gdk/Adw there**.
  `prefs.js` (if added later) is the opposite: GTK4/Adwaita only,
  subclassing `ExtensionPreferences`. Our GUI is the Rust app, so
  prefs may stay minimal or absent.
- **Lifecycle reality:** on Wayland there is no shell restart-in-place
  (`Alt+F2 r` is X11-only). Installing/updating an extension requires
  logging out and back in for the shell to load the new code. Nested/
  devkit shells (`gnome-shell --devkit --wayland` on GNOME 49+,
  `--nested` earlier) are the development loop.
- **D-Bus from an extension is a known pattern:** export an object
  with `Gio.DBusExportedObject.wrapJSObject(xml, impl)` and
  `export(Gio.DBus.session, path)`, optionally owning a well-known
  name via `Gio.bus_own_name`. Existing extensions (e.g. window-calls,
  ddterm-style companions) use exactly this to let an external app
  drive shell-side behaviour. Security note: the exported object
  lives on the shell's session-bus connection; keep the interface
  minimal and treat callers as untrusted input (validate paths/args;
  a sandboxed app that can talk to any shell-owned name may reach it,
  so never expose generic window-manipulation or code-exec methods).

## 3. How known extensions actually do live wallpaper

Two reference points, studied for approach — not copied:

**Hanabi** (`hanabi-extension@jeffshee.github.io`, GPL-3.0) — the
best-known GNOME live-video-wallpaper extension. Architecture
(45–50 JS branch; 50+ TypeScript rewrite, Wayland-only):

- The extension runs in the shell and manages window/actor placement
  and auto-pause (fullscreen, etc.).
- Video decoding/rendering happens in a **separate GTK4 renderer
  process** (GJS + `gtk4paintablesink` from GStreamer by default,
  optionally Clapper's `clappersink`), communicating with the
  extension over D-Bus. The stated reason matches our principle:
  protect the shell from renderer crashes.
- Requires the GTK4 GStreamer media backend
  (`libgtk-4-media-gstreamer` on Debian/Ubuntu); hardware decode
  depends on GStreamer plugins (e.g. NVDEC via `nvcodec`) and is a
  per-machine property, with known NVIDIA/CPU-usage troubleshooting.
- Known friction: conflicts with other background-touching extensions
  (e.g. Blur My Shell needs the renderer blacklisted), per-GNOME-version
  branches, shell restart on install.

**gnome-wallpaper-engine** (and forks) — clones a renderer window's
Clutter actor (`Clutter.Clone` of the window actor) into
`backgroundGroup`, per monitor, with crop-to-fill maths done by
scaling/positioning the clone inside a clipped container actor.
This confirms two things: (a) actors added to the background group
render above the static background and below windows/icons/panels;
(b) per-monitor aspect handling must be explicit — naive resizing
stretches on mixed-aspect multi-monitor setups.

**Blur My Shell** (not a wallpaper, but the canonical background
consumer) confirms the touchpoints: `Main.layoutManager._backgroundGroup`,
`Meta.BackgroundActor({meta_display: global.display, monitor})`,
`Meta.BackgroundGroup`, and `Main.layoutManager`'s
`'monitors-changed'` signal for rebuilding per-monitor actors.

### Layering, precisely

Shell scene-graph order (bottom → top), simplified:

```
background group   ← static Meta.BackgroundActor(s) + OUR actor(s)
window group       ← application windows (incl. desktop-icons window)
ui group           ← panels, overview, notifications, OSDs
```

Desktop icons on GNOME are drawn by an extension/app window (e.g.
Desktop Icons NG) in the window layer, so a background-group actor is
automatically **below icons and below panels**, and above the static
wallpaper if added after the static background actors. Taskbar/pager
concerns are automatic: shell actors are not windows, so they never
appear in the dock, alt-tab or workspace pager. Input: our actor must
be `reactive: false` so it never eats clicks meant for the desktop.

Caveats that need on-device verification: exact behaviour in the
overview (background actors are also used there, often blurred/
dimmed), lock screen (separate background group — live wallpaper
should *not* appear there unless deliberately designed), and
interaction with other background-modifying extensions.

## 4. Frame-channel options (renderer → extension actor)

The extension owns the actor; something must put pixels in it.
Options evaluated for M4:

### A. Renderer window + `Clutter.Clone` (Hanabi/wallpaper-engine style)
Renderer process creates its own (hidden/offstage-managed) window
surface; extension clones its window actor into the background group
per monitor.
- ✅ Proven in shipping extensions; decoding fully out of the shell;
  GStreamer sink choice stays in the renderer (`gtk4paintablesink`,
  GL sinks, etc.).
- ⚠️ The source window must exist and be mapped in a way Mutter
  composites but the user doesn't see as a normal window — the
  extension manages its stacking/visibility, which is fiddly and
  version-sensitive. Clone scaling/crop is manual.
- ⚠️ Extra compositing pass; performance depends on buffer sharing.

### B. PipeWire stream → extension-side texture
Renderer publishes frames via GStreamer `pipewiresink`; extension
consumes the PipeWire node and uploads to a Clutter texture/content.
- ✅ Clean process separation; PipeWire is the native media bus on
  modern GNOME; DMA-BUF buffers possible in principle.
- ⚠️ There is no turnkey "PipeWire node → Clutter actor" API in the
  shell; we'd be writing/maintaining that glue in GJS + GI, including
  format negotiation and buffer lifetime. **Unverified** — needs a
  spike on-device before committing.

### C. Extension-hosted GStreamer (`gi://Gst`, playbin → Clutter sink)
Decode inside `gnome-shell` itself.
- ✅ Fewest moving parts on paper.
- ❌ A decoder crash/hang takes down the whole session. Historical
  `clutter-gst` is effectively unmaintained for modern Mutter/Clutter;
  sink availability in the shell process is not something to bet the
  desktop on. **Rejected** on stability grounds alone.

### D. Shared file / image sequence + actor reload
Renderer writes frames/poster to a file; extension shows it as a
static image actor, updated on change.
- ✅ Trivially safe; fine for still images and pause/poster states.
- ❌ Not video. Useful only as the fallback/poster path.

### Recommendation

**Start with A** (renderer process + clone into background group),
because it is the approach with shipping precedent on GNOME 45–50 and
keeps decoding out of the shell. Keep the D-Bus control interface
(§5) independent of the frame channel so B can replace A later if a
PipeWire spike proves out. Use D for still images, paused state and
the crash fallback. Explicitly **not** C.

Unknowns that only on-device testing can settle (M4 spike list):
clone behaviour across 45→51, overview/lock-screen appearance,
fractional-scaling geometry, mixed-refresh multi-monitor, HDR/wide-
gamut handling, and real CPU/GPU cost vs. the §6 targets.

## 5. Design (as implemented)

```
┌──────────────┐  D-Bus (session)   ┌──────────────────────────────┐
│ hk-gui /     │ ─────────────────▶ │ GNOME Shell extension        │
│ supervisor   │  net.hotshells.    │  - owns Clutter actor(s) in  │
│ (Rust)       │  HKLiveWallpaper   │    _backgroundGroup          │
└──────┬───────┘                    │  - per-monitor geometry      │
       │ spawn/supervise            │  - monitors-changed rebuild  │
┌──────▼───────┐  frames (opt. A)   │  - fullscreen/battery hints  │
│ hk-renderer  │ ─────────────────▶ │                              │
│ (Rust+Gst)   │                    └──────────────────────────────┘
└──────────────┘
```

### D-Bus interface: `net.hotshells.HKLiveWallpaper`

- Bus name: `net.hotshells.HKLiveWallpaper`
- Object path: `/net/hotshells/HKLiveWallpaper`
- Methods (implemented; rendering confirmed via GetStatus):
  - `Ping() → (s version, s shell_version)` — liveness + version probe.
  - `SetWallpaper(s media_path, s fit_mode, i monitor)` — request
    display; `monitor = -1` means all. Images render immediately
    via the still file actor; video/GIF render once AttachSource
    clones the renderer window.
  - `AttachSource(s window_title, i monitor)` — clone the named
    renderer window into the background group for that monitor.
  - `ClearWallpaper(i monitor)` — remove live actor(s), reveal static.
  - `SetPaused(b paused, s reason)` — pause/resume hints.
  - `GetStatus() → (s json)` — JSON status: actors per monitor,
    current media, paused state, last error.
- Signals (planned): `MonitorsChanged`, `FullscreenChanged(b)`,
  `Error(s message)`.

### Actor management

- On `enable()`: read settings, export D-Bus, connect
  `Main.layoutManager` `'monitors-changed'`, build actors.
- Per monitor: a clipped container `Clutter.Actor` sized/positioned
  to the monitor geometry, `reactive: false`, added to
  `Main.layoutManager._backgroundGroup` (guarded: if the field is
  absent or not an actor, log and disable gracefully — never throw
  the shell), holding the video clone or still actor child.
- Crop-to-fill: scale child by `max(mw/vw, mh/vh)`, centre, clip to
  container (the maths the wallpaper-engine fix in §3 demonstrates).
- On `monitors-changed`: tear down and rebuild all actors from
  `Main.layoutManager.monitors` (index, geometry, scale).
- On `disable()`: disconnect signals, destroy actors, unexport D-Bus,
  release the bus name. The static wallpaper must be exactly as it
  was before enable.
- **Shell restart / re-login:** extension state is rebuilt from
  GSettings + a fresh `SetWallpaper` from the app; the app must
  re-probe (`Ping`) rather than assume the extension survived.
  The renderer is supervised by the app, not the shell, so a shell
  restart does not orphan decode processes beyond the supervisor's
  normal reaping.

### Settings (GSettings)

Schema `net.hotshells.hk-live-wallpaper`:
`enabled` (bool), `media-path` (string), `fit-mode` (string),
`pause-on-fullscreen` (bool), `pause-on-battery` (bool),
`fps-cap` (int). The Rust app is the primary writer via D-Bus;
GSettings is the extension's persistent memory across shell restarts.

## 6. Performance & behaviour targets (to verify, not claimed)

- ≤30 fps, crop-to-fill, seamless loop (renderer-side, M3).
- Pause when a fullscreen window covers the monitor, on battery
  (if enabled), and when the screen is locked/off.
- Renderer crash ⇒ actor hidden, static wallpaper visible, error via
  `GetStatus`/signal; no shell instability, ever.
- CPU cost measured per GPU/driver with the M3 verification method
  before any "hardware accelerated" wording is used for GNOME.

## 7. Explicit non-goals / unsupported

- ❌ `wlr-layer-shell` / `gtk4-layer-shell` on GNOME.
- ❌ Positioning or stacking arbitrary app windows from the extension
  beyond our own renderer surface management (option A), and never
  as a generic service for other apps.
- ❌ Decoding inside the shell process.
- ❌ Lock-screen live wallpaper (separate surface; not in M4 scope).
- ❌ Claiming GNOME 51 (or any version) support before on-device tests.

## References

- GJS Guide — Anatomy of an Extension; Porting to GNOME 45 (ESM);
  Extension base class: https://gjs.guide/extensions/
- GNOME Shell / Mutter: layer-shell requests mutter#973,
  gnome-shell#1141 (closed; Mutter does not implement
  `zwlr_layer_shell_v1`).
- Hanabi live-wallpaper extension (approach reference):
  https://github.com/jeffshee/gnome-ext-hanabi
- Blur My Shell (background-group touchpoints reference):
  https://github.com/aunetx/blur-my-shell
- `gnome-extensions(1)` man page: `pack` / `install` / `enable`.
