# HK Live Wallpaper — Roadmap

> Milestones are sequential in intent, but M4 (GNOME extension) and M5
> (Windows host) can proceed in parallel once M1–M3 contracts exist.
> A milestone is done when its acceptance criteria are demonstrated —
> not when the code merely compiles.

Made with ❤️ by [HotShells WSP](https://www.hotshells.net)

---

## M1 — Core foundation *(done, 2026-12-19)*

**Goal:** the portable heart of the app, testable without any desktop.

Scope:

- Cargo workspace: `hk-core`, `hk-gui`, `hk-renderer`,
  `hk-host-linux`, `hk-host-windows`.
- `hk-core`: vault (copy-on-add, SHA-256 dedupe, sharded storage),
  SQLite index, media kinds (image/GIF/video), playlists with
  shuffle + timed rotation model, `.hkvault` export/import with
  hash verification.
- `WallpaperHost` / `MediaRenderer` traits and shared types.
- `hk-gui` egui/eframe shell that opens and talks to `hk-core`.
- Docs, GNOME extension scaffold, CI, packaging plans (this change).

Acceptance criteria:

- [x] `cargo test --workspace` green on Linux and Windows CI.
- [x] Adding the same file twice stores one physical copy (test).
- [x] Adding a file, then deleting the original, leaves the vault
      item fully usable (test).
- [x] `.hkvault` round-trip: export → wipe vault → import restores
      items + playlists; a corrupted entry is rejected by hash check
      (tests).
- [x] `cargo fmt --check` and `clippy -D warnings` clean.

Risks: SQLite schema churn later (mitigate: versioned migrations from
day one); over-designing traits before hosts exist (mitigate: traits
stay minimal until M4/M5 feedback).

## M2 — GUI complete + thumbnails *(done, 2026-12-19)*

**Goal:** a user can manage a library end-to-end in the GUI.

Scope (delivered):

- Gallery: responsive thumbnail grid (image/GIF first frame via the
  `image` crate, video poster frame via GStreamer, hash-keyed disk
  cache), play badge on animated media, search, favorites filter,
  sorting, context menus, native multi-select Add Photo/Add Video
  dialogs (rfd; xdg-portal on Linux), Add URL direct-media download
  into the same copy-on-add/dedupe path.
- Playlist editor: create/rename/delete, add/remove/reorder,
  active-playlist selection, shuffle toggle, rotation interval.
- Preview panel: large image, animated GIF preview (real decoded
  frames), video poster frame labelled as such (live video preview
  is M3 renderer IPC), full metadata, display assignment persisted,
  Apply/Stop honestly Unsupported until M4/M5.
- Displays page: real host enumeration, per-display assignment.
- Performance page: 24/30/60 fps cap, pause preferences (one standard cover-fit, no fit options)
  (enforcement M3), real `hk-renderer --check` output.
- Settings page: vault location/stats, `.hkvault` export/restore via
  dialogs, verify-library report, about/branding.
- All import/download/thumbnail/backup/verify work on background
  threads with progress + toast feedback; brand theme throughout.

Acceptance criteria:

- [x] Thumbnails generate without blocking UI (background jobs,
      hash-keyed cache; image/GIF/video poster tests). A 100-item
      import soak on real hardware is still worth doing in M3.
- [x] Shuffle does not repeat until the playlist is exhausted
      (core test). Rotation *advancing on a live desktop* needs
      M3 supervisor + M4/M5 attach — settings are stored and wired.
- [x] GUI remains responsive while thumbnail/import work happens
      off the UI thread (job channel architecture).
- [x] Empty/error states are honest (no fake "applied" success;
      visually smoke-tested under Xvfb with a seeded vault).

Risks: thumbnail extraction for exotic codecs (mitigate: GStreamer
discoverer where available, graceful placeholder that *says* it is a
placeholder); egui image-cache memory (bounded cache).

## M3 — GStreamer renderer *(implemented + offline-verified 2026-12-19; real-desktop acceptance pending)*

**Goal:** real video/GIF playback as a surface the hosts can place.

Scope:

- `hk-renderer` behind the `gstreamer` feature: pipeline construction,
  seamless in-pipeline looping (segment seek, no pipeline restart),
  crop-to-fill, 30 fps cap, pause/resume, control IPC per
  `ARCHITECTURE.md`.
- Hardware decode: NVDEC (NVIDIA) and VAAPI (Intel/AMD) where present,
  software fallback otherwise — with the actual path reported.
- Pause on fullscreen app / battery; crash-loop breaker in supervisor.

**Hardware-decode verification method** (required before any claim):

1. Inspect the constructed pipeline (`GST_DEBUG`/pipeline dump) and
   confirm the decoder element is `nvh264dec`/`nvcodec` or
   `vaapih264dec`/`vah264dec` (or codec equivalents), not `avdec_*`.
2. Confirm frames stay in GPU memory through the sink path where the
   design requires it (caps features, e.g. `memory:DMABuf`/GL).
3. Measure CPU over 60 s of 1080p playback and compare against the
   forced-software path on the same machine/clip.
4. Record GPU model, driver version, GStreamer version and clip codec
   with the result. Claims are per-configuration, never generic.

Acceptance criteria:

- [~] 1080p H.264 + VP9 loop seamlessly: headless 20 s H.264 loop
      (3 loops, no respawn) + VP9 load/rotation verified; 10 min
      soak + visible-seam check still owed on a real desktop.
- [~] FPS cap honoured (29.9–30.4 at cap 30; 23.97 at cap 24);
      pause/resume via control IPC verified headless (0 fps paused);
      fullscreen/battery enforcement implemented, real-session
      verification pending.
- [~] Killing the renderer triggers breaker restart with death
      reason logged (headless kill -9 test); repeated-kill give-up
      is unit-tested, GUI error surface implemented.
- [x] Decode path shown matches pipeline inspection: heartbeat
      reports the decoder element actually in the pipeline
      (nvh264dec/nvvp9dec on RTX 3060, driver 620.73.04,
      GStreamer 1.28.7); software path reported honestly when used.

Risks: driver/plugin variance across distros; DMA-BUF/GL interop
differences; codec licensing in distro plugin sets (document required
packages, never bundle questionable codecs silently).

## M4 — GNOME Shell extension *(implemented + headless-verified 2026-12-19; real-desktop visual acceptance pending)*

**Goal:** live wallpaper on GNOME/Wayland, done the only way Mutter
allows: an extension-owned Clutter actor in the background group, fed
by the separate renderer process. Full spec:
[`GNOME-INTEGRATION.md`](GNOME-INTEGRATION.md).

Scope:

- Extension as an **independently tested component**: its own install
  path, its own manual test matrix per GNOME version, no assumption
  that "works on 47" implies "works on 51".
- D-Bus interface `net.hotshells.HKLiveWallpaper` between app and
  extension; per-monitor background actors; monitor hotplug and
  shell-restart handling; frame channel chosen per the spec's
  recommendation and proven on-device.

Acceptance criteria:

- [~] Headless GNOME Shell 51.0 (virtual monitor, isolated
      HOME/D-Bus): extension enables, clone placed in background
      group at correct crop, apply/rotation/still/stop all clean.
      Real session behind-icons/below-panels visual check is the
      pending watched test. Screenshot API is denied headless, so
      pixel-motion proof also waits for that test.
- [ ] Monitor plug/unplug and resolution change recover without
      restarting the session (monitors-changed rebuild implemented,
      untested with real hotplug; multi-monitor untested).
- [~] Stopping the renderer cleanly reveals the static wallpaper
      (headless-verified, clones removed on source destroy);
      enable/disable cycles on a real session still owed.
- [~] GNOME 51.0 headless-tested; 45–50 listed as targets only,
      real-session support unclaimed for every version until the
      watched test.

Risks: private shell internals (`Main.layoutManager._backgroundGroup`)
can change between releases — this is the single biggest maintenance
risk in the project; frame-channel performance (see spec options);
extension review constraints if ever submitted to extensions.gnome.org.

### Watched-test defects (2026-12-20, fixed in code, retest pending)

1. Renderer SIGSEGV ~2 s after Apply on the real desktop: GTK4 GSK
   Vulkan `vkAllocateMemory` out-of-device-memory on NVIDIA.
   Supervisor + renderer now default `GSK_RENDERER=ngl` (explicit
   user override respected).
2. Closing the GUI window killed the wallpaper. Playback moved to
   a detached daemon (`hk-gui --daemon`, Unix-socket JSON protocol,
   single-instance); GUI is a client that reconnects and shows true
   state; Stop stops the daemon; assignment persisted + XDG
   autostart (`--daemon --restore`, retrying while the shell
   extension loads) restores on login.
3. No launch path from Extension Manager: extension ships
   `prefs.js` (Adw) with Open HK Live Wallpaper button
   (~/.local/bin → watched-test bundle → PATH), D-Bus status row,
   and schema toggles (pause fullscreen/battery, fps cap).

## M5 — Windows WorkerW host

**Goal:** live wallpaper on Windows behind the desktop icons.

Scope:

- `hk-host-windows`: locate/create the `WorkerW` layer behind the
  icon `SysListView32`, parent the renderer surface per monitor,
  handle Explorer restart, display change, DPI scaling.
- Renderer surface on Windows (GStreamer sink into the hosted window),
  pause on fullscreen/battery via Windows APIs.

Acceptance criteria:

- [ ] Video/GIF/image plays behind icons on single- and multi-monitor
      setups; icons remain clickable; taskbar unaffected.
- [ ] Explorer restart and monitor change recover automatically.
- [ ] Stopping the app restores the static wallpaper cleanly.
- [ ] No always-on-top/floating fallback is ever presented as success.

Risks: `WorkerW` behaviour varies across Windows builds; Explorer
restart races; per-monitor DPI. Mitigation: defensive re-probing and
honest error reporting instead of silent degradation.

## M6 — Packaging + CI release

**Goal:** installable artefacts a user can trust.

Scope:

- Linux `.deb` for Debian/Ubuntu (see `packaging/linux/`): binary,
  desktop file, icon, GNOME extension payload, declared dependencies.
- Windows `.exe` installer (see `packaging/windows/`): native binary,
  GStreamer runtime handling, uninstaller. No WebView, ever.
- CI release workflow: tagged builds produce artefacts with checksums;
  CI runs fmt/clippy/tests on Linux + Windows and the extension
  syntax check on every push.

Acceptance criteria:

- [ ] Clean-VM install of the `.deb` on current Ubuntu LTS + Debian
      stable; app launches, extension installs/enables.
- [ ] Clean-VM install/uninstall of the `.exe` on Windows 11.
- [ ] Release artefacts are reproducible from the tag by CI alone.

Risks: GStreamer runtime size/licensing on Windows; distro GStreamer
version spread on Linux; code-signing cost/process for Windows.

---

## Cross-cutting risks

| Risk | Impact | Mitigation |
|---|---|---|
| GNOME private APIs change | M4 breaks per release | Thin extension, per-version test matrix, graceful fallback to static wallpaper |
| HW decode unavailable on user GPU/driver | High CPU | Verify + report decode path; fps cap; pause policies |
| Renderer crash loop | Desktop flicker/CPU burn | Supervisor breaker with backoff (M3) |
| Codec/plugin absence | "Video won't play" | Clear dependency docs + in-app diagnosis, no silent failure |
| Scope creep into web tech | Bloat, against project rules | Native-only principle in `ARCHITECTURE.md`; CI has no Node in the product |

- v7 (2026-12-20): Mabel mechanism adopted (direct DMA-BUF/offload pipeline, still-frame fallback, compat guards); WaylandClient launch deferred with rationale in README. Watched retest pending.

## v9 mechanism change (2026-12-20)
Reparent-into-backgroundGroup architecture deleted after 3rd
freeze-on-window-switch. Extension launches renderer via
Meta.WaylandClient, adopts DESKTOP toplevel (Mabel mechanism),
owns breaker 3/60s; daemon sends assignment only. Retest pending.
- v9 (2026-12-20): **visually PERFECT live** (Hesham 15:09) — DESKTOP mechanism confirmed.
- v10 (2026-12-20): Add URL text input focus fix (stable id, focus-once, Enter/Esc).
