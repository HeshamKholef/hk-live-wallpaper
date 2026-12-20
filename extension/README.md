# HK Live Wallpaper — GNOME Shell Extension

Made with ❤️ by [HotShells WSP](https://www.hotshells.net)

UUID: `hk-live-wallpaper@hotshells.net`

## Status: M4 implemented, headless-verified, watched test pending

The extension renders: video/GIF via a `Clutter.Clone` of the
hk-renderer GTK4 window placed in per-monitor containers in the
shell background group (source window moved offscreen, non-reactive,
no-cull effect), stills via an `St.Icon` file actor. `GetStatus`
reports `"rendering": true` only when a clone/still is actually
placed.

Verified 2026-12-19 in a headless GNOME Shell 51.0 session
(virtual monitor, isolated HOME/D-Bus): enable, Ping/GetStatus,
apply, seamless loop, playlist rotation, renderer-kill breaker
restart, still image, clean stop. **Not yet visually verified on
a real desktop** — behind-icons/below-panels on real hardware is
the pending watched test. `metadata.json` lists 45–51 as targets;
only 51.0 has been exercised (headless).

We deliberately do not spawn the renderer via
`Meta.WaylandClient.new_subprocess`: live evidence on GNOME 51
showed that route dying silently in a reference extension. The
Rust supervisor owns the renderer and logs its death reason.

## Why an extension at all?

Mutter does not implement `wlr-layer-shell`, so `gtk4-layer-shell`
and normal windows cannot become a GNOME Wayland wallpaper. The
extension owns the background surface; the Rust renderer feeds it.
Full analysis: [`../docs/GNOME-INTEGRATION.md`](../docs/GNOME-INTEGRATION.md).

## Install for testing

From this directory (`extension/`):

```sh
# Pack from the repository root (packing "." inside extension/
# segfaulted the GNOME 51 pack tool in our testing):
gnome-extensions pack extension --extra-source=geometry.js \
  --out-dir=/tmp --force

# Install into ~/.local/share/gnome-shell/extensions/
gnome-extensions install --force \
  /tmp/hk-live-wallpaper@hotshells.net.shell-extension.zip
```

Then **log out and back in** (on Wayland the shell cannot restart in
place to load new extension code), and enable:

```sh
gnome-extensions enable hk-live-wallpaper@hotshells.net
gnome-extensions info hk-live-wallpaper@hotshells.net
```

Manual alternative (development loop):

```sh
mkdir -p ~/.local/share/gnome-shell/extensions/hk-live-wallpaper@hotshells.net
cp -r extension.js geometry.js metadata.json schemas \
  ~/.local/share/gnome-shell/extensions/hk-live-wallpaper@hotshells.net/
glib-compile-schemas \
  ~/.local/share/gnome-shell/extensions/hk-live-wallpaper@hotshells.net/schemas
# log out / back in, then enable as above
```

Nested-shell development (no logout): `gnome-shell --devkit --wayland`
(GNOME 49+; `--nested` on earlier versions), typically via
`dbus-run-session`.

## Verify the extension

```sh
# Extension is loaded and enabled:
gnome-extensions list --enabled | grep hk-live-wallpaper

# D-Bus surface responds:
gdbus call --session \
  --dest net.hotshells.HKLiveWallpaper \
  --object-path /net/hotshells/HKLiveWallpaper \
  --method net.hotshells.HKLiveWallpaper.Ping

gdbus call --session \
  --dest net.hotshells.HKLiveWallpaper \
  --object-path /net/hotshells/HKLiveWallpaper \
  --method net.hotshells.HKLiveWallpaper.GetStatus

# Logs:
journalctl -f -o cat /usr/bin/gnome-shell | grep hk-live-wallpaper
```

Expected: `Ping` returns `('0.2.0-m4', '<shell version>')`;
`GetStatus` returns JSON with `"rendering": false` before any
apply and one container per monitor; the desktop looks exactly as
before until the app applies a wallpaper.

## D-Bus interface

Bus name `net.hotshells.HKLiveWallpaper`, object
`/net/hotshells/HKLiveWallpaper`:

| Method | Behaviour |
|---|---|
| `Ping() → (s, s)` | Extension version + real shell version |
| `SetWallpaper(s path, s fit, i monitor)` | Records + persists; images render via still actor immediately; video/GIF render on AttachSource |
| `AttachSource(s title, i monitor)` | Clone named renderer window into background group; source offscreen |
| `ClearWallpaper(i monitor)` | Remove clones/stills, reveal static wallpaper |
| `SetPaused(b, s reason)` | Records pause state |
| `GetStatus() → s` | JSON status; `rendering` true only when clone/still placed |

Signals: `MonitorsChanged`, `FullscreenChanged(b)` (1 s poll of
window fullscreen state), `Error(s)` (attach/render failures and
renderer-window destruction).

## Settings

GSettings schema `net.hotshells.hk-live-wallpaper`
(`schemas/net.hotshells.hk-live-wallpaper.gschema.xml`): `enabled`,
`media-path`, `fit-mode`, `pause-on-fullscreen`, `pause-on-battery`,
`fps-cap`.

## Disable / remove

```sh
gnome-extensions disable hk-live-wallpaper@hotshells.net
gnome-extensions uninstall hk-live-wallpaper@hotshells.net
```

Disabling must leave the static wallpaper exactly as it was. If it
doesn't, that's a bug — please report it with your GNOME version.
