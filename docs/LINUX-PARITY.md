# Linux parity — HK Live Wallpaper

Made with ❤️ by [HotShells WSP](https://www.hotshells.net)

How the Linux/GNOME build matches the Windows behaviour (V4 video
behind icons, shared `E:\HKMedia\LiveWallpaper` folder), what is
wired where, and what is honestly not claimed yet. Code:
`crates/hk-host-linux` (supervisor, daemon, library scan, autostart),
`crates/hk-gui` (controls + CLI), `extension/` (GNOME Shell).

## Parity matrix

| Behaviour | Windows | Linux | Where |
|---|---|---|---|
| Play video behind icons | WorkerW/Progman surface (V4 verified on hk-pc) | GNOME extension launches `hk-renderer` via `Meta.WaylandClient`, adopts it as a DESKTOP toplevel; still-frame fallback under it | `extension/extension.js`, `supervisor.rs::show` |
| Play (apply) | GUI/daemon apply | GUI **Apply**, playlist **Apply playlist**, Settings **Play folder**, CLI `--play-library` | `app.rs`, `main.rs` |
| Stop | detach + restore static wallpaper | GUI **Stop**, CLI `--stop`, desktop action; extension kills renderer, restores the user's GNOME wallpaper, daemon removes saved assignment + autostart and exits | `daemon.rs` `Stop`, extension `ClearWallpaper` |
| Next | folder/playlist advance | GUI **Next** (preview panel + Settings), CLI `--next`, desktop action. Shuffle-aware, resets the rotation timer, persists the advanced item so login restore resumes there. Single wallpaper = typed error, not a silent re-apply | `supervisor.rs::next`, daemon `Next` |
| Pause (manual) | — | GUI **Pause/Resume**, CLI `--pause`/`--resume`, desktop actions. Wins over automatic policy, survives Next/rotation, cleared by Stop | `supervisor.rs::set_manual_pause` |
| Pause on fullscreen | policy in settings | Extension `in-fullscreen-changed` → `FullscreenChanged` signal → supervisor policy → D-Bus `SetPaused` → renderer pause. Also synced from extension `GetStatus` (apply-while-fullscreen and missed signals), and a GUI toggle change is pushed to the running daemon immediately (`update_settings`) | `extension.js::_updateFullscreen`, `pause.rs`, `supervisor.rs::evaluate_pause` |
| Pause on battery | policy in settings | sysfs `/sys/class/power_supply/BAT*/status` == `Discharging`, checked on apply and every 10 s. No battery = never pauses | `pause.rs` |
| Shared library folder | `E:\HKMedia\LiveWallpaper`, recursive video scan | `~/HKMedia/LiveWallpaper` by default, configurable (below); recursive scan, **Scan & import into vault** or **Play folder** in place | `library.rs`, Settings page |
| Autostart / login restore | opt-in autostart entry | Per-user XDG autostart `hk-gui --daemon --restore`; written on Apply, removed on Stop, toggleable in Settings (opt-out is respected by Apply). Restore waits for extension `Ping`, retries, and exits cleanly if nothing was ever applied | `autostart.rs`, `daemon.rs` |
| GUI close keeps wallpaper | daemon owns playback | Same: detached daemon owns supervisor; GUI is a client over a Unix socket | `daemon.rs` |
| Crash-loop breaker | — | Extension respawns renderer max 3 in 60 s, then the still frame stays | `extension.js` |

Not claimed / known gaps:

- **Behind-icons on a real GNOME session is still the pending
  watched test** (`capabilities().behind_icons` stays `false` until
  seen). Headless GNOME proof exists; do not quote it as desktop
  proof.
- `.m4v` / `.wmv` are accepted by the Windows folder scan but are
  **not applyable on Linux yet** (`hk_core::MediaKind` does not know
  them). The Linux scan counts and reports them as skipped instead
  of returning files that would fail on Apply.
- Multi-monitor clone-per-monitor is implemented in the extension
  path but `multi_monitor` stays unclaimed until verified on real
  hardware. Apply targets the selected/primary monitor.
- Extension preferences (gear icon) pause/fps rows are **disabled
  on purpose**: policy lives in the app's Performance page and is
  enforced by the daemon; the extension only reports fullscreen
  and obeys `SetPaused`. The old schema toggles were never read.

## Shared library folder

Resolution order (first match wins):

1. `$HK_LIVE_WALLPAPER_LIBRARY_DIR`
2. `library_dir` in `~/.config/hk-live-wallpaper/config.json`
   (`$XDG_CONFIG_HOME` respected; `~/…` is expanded)
3. `~/HKMedia/LiveWallpaper`

Dual-boot with Windows: mount the NTFS volume and point the folder
at the same files, e.g. in Settings → Shared library folder, or:

```json
{ "library_dir": "/media/<user>/<volume>/HKMedia/LiveWallpaper" }
```

Scan rules (`library.rs`, read-only):

- Recursive to depth 4 below the root (same cap as the Windows
  walk); a single media file is also accepted as the "folder".
- Applyable kinds only: video `mp4 webm mkv mov avi`, image
  `png jpg jpeg webp bmp`, `gif`. `.m4v`/`.wmv` counted as skipped.
- Hidden files/folders skipped; symlinked **directories** are not
  followed (loop safety), symlinked files count.
- Deterministic case-insensitive sort; hard cap 10 000 items with
  an explicit `truncated` flag; unreadable folders are warnings,
  a missing folder is a typed error naming how to fix it.

Two ways to use it:

- **Scan & import into vault** — copies into the vault, SHA-256
  deduped, originals untouched. Playback then survives the shared
  drive being unmounted. Re-scan any time; known files report as
  duplicates.
- **Play folder** — applies the scanned list in place as a
  playlist (rotation interval/shuffle from saved settings; set
  them on the Playlist page). Next advances; the saved assignment
  points at the folder paths, so login restore needs the drive
  mounted.

CLI equivalents:

```sh
hk-gui --scan-library [folder]    # list what would play, play nothing
hk-gui --play-library [folder]    # scan + apply as playlist
hk-gui --next | --pause | --resume | --stop | --status
```

The packaged `.desktop` file exposes Next/Pause/Resume/Stop as
desktop actions (right-click the app icon), which call the same CLI.

## Play / stop / next / pause wiring

```text
GUI buttons ─┐
CLI flags ───┼─ Unix socket (newline JSON) ─ daemon ─ supervisor ─┬─ D-Bus ─ GNOME extension ─ hk-renderer
Desktop acts ┘   apply_single/apply_playlist/                     └─ pause policy (fullscreen signal,
                 next/pause/stop/status/update_settings              battery sysfs, manual)
```

- Daemon socket: `$XDG_RUNTIME_DIR/hk-live-wallpaper/daemon.sock`;
  single-instance by socket bind; log beside it (`daemon.log`).
- Status replies carry `active`, `paused`, `manual_pause`,
  `fullscreen`, `playlist_len`, `playlist_index`, `autostart` and a
  human `label` (`Playback: paused (fullscreen app in front) …`),
  so the GUI never claims "playing" while paused.
- Pause policy defaults: pause on fullscreen **and** on battery
  (`Settings::default`); both toggleable on the Performance page,
  effective immediately on the running wallpaper.
- No floating-window fallback, ever: if the extension is absent or
  does not confirm rendering within 10 s, the assignment is
  cleared and a typed error is shown.

## Autostart details

- Entry: `~/.config/autostart/hk-live-wallpaper.desktop` with
  `Exec="<hk-gui path>" --daemon --restore` (path quoted/escaped).
- Written on every successful Apply/Play, removed on Stop —
  unless Settings → Login autostart is off, which records
  `"autostart": false` in `config.json` and Apply respects it.
- Turning it on in Settings writes the entry immediately; if no
  wallpaper was ever applied, the login daemon exits instead of
  idling (nothing to restore).
- Packaging never installs a system-wide autostart entry and
  maintainer scripts never write into the user's home; the `.deb`
  ships this document in `/usr/share/doc/hk-live-wallpaper/`.

## Verify (offline, no desktop needed)

```sh
PATH=$HOME/.cargo/bin:$PATH cargo test -p hk-host-linux
PATH=$HOME/.cargo/bin:$PATH cargo test -p hk-gui --no-default-features
hk-gui --scan-library ~/HKMedia/LiveWallpaper   # read-only listing
hk-gui --status                                  # stopped is a valid answer
```

Real-desktop verification still owed: apply a video on GNOME
Wayland, confirm behind icons + clickable icons, fullscreen pause,
Next/Pause/Stop from GUI and desktop actions, logout/login restore.
