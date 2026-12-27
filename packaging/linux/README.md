# Packaging — Linux (.deb)

> Status: `build-deb.sh` in this directory builds the `.deb` today
> (manual `dpkg-deb` staging). The cargo-deb plan below remains the
> M6 alternative; the layout contract is the same either way.
> Behaviour parity (shared library folder, play/stop/next/pause,
> autostart) is documented in `docs/LINUX-PARITY.md`, which the
> `.deb` ships in `/usr/share/doc/hk-live-wallpaper/`.

Made with ❤️ by [HotShells WSP](https://www.hotshells.net)

## Target

Debian/Ubuntu (`.deb`), amd64 first; arm64 if CI runners allow.
GNOME on Wayland is the supported desktop for live wallpaper (via the
bundled Shell extension). The GUI/vault work on other desktops, but
live-wallpaper placement outside GNOME is not claimed.

## Approach: cargo-deb, with manual dpkg-deb as fallback

Preferred: [`cargo-deb`](https://github.com/kornelski/cargo-deb),
driven from `[package.metadata.deb]` in the GUI crate's `Cargo.toml`
(added in M6, not before — no dead config). It handles the control
file, maintainer scripts and asset layout with the least bespoke
shell. If its limitations bite (multi-binary layout, extension
payload, schema compilation), fall back to a hand-rolled
`dpkg-deb --build` staging tree in CI — the layout below is the
contract either way.

## Package layout (contract)

```
hk-live-wallpaper_<version>_amd64.deb
  usr/bin/hk-gui (+ hk-live-wallpaper symlink)  GUI + supervisor binary
  usr/bin/hk-renderer                           renderer process (M3+)
  usr/share/applications/hk-live-wallpaper.desktop
  usr/share/icons/hicolor/<size>x<size>/apps/hk-live-wallpaper.png  (transparent H logo)
  usr/share/gnome-shell/extensions/hk-live-wallpaper@hotshells.net/
      extension.js
      metadata.json
      schemas/net.hotshells.hk-live-wallpaper.gschema.xml
      schemas/gschemas.compiled
  usr/share/doc/hk-live-wallpaper/{README.md,copyright,changelog.gz}
```

Notes:

- **Extension install path:** system-wide extensions live in
  `/usr/share/gnome-shell/extensions/<uuid>/`. Installing there makes
  the extension *available*; the user still enables it (the app
  guides this and probes via D-Bus `Ping`). Per-user installs
  (`~/.local/share/gnome-shell/extensions/`) remain the testing path
  in `extension/README.md`. Never write into the user's home from a
  maintainer script.
- **Schema:** ship the XML *and* a compiled `gschemas.compiled`
  (built in CI with `glib-compile-schemas`), or compile in
  `postinst` — decide in M6 and test both install and upgrade.
  A missing compiled schema means settings silently fall back to
  defaults, which is exactly the kind of quiet failure we avoid:
  the app must detect it via the D-Bus/status probe.
- **Desktop file:** `hk-live-wallpaper.desktop` in this directory is
  the source of truth (Categories, StartupWMClass, icon name). Its
  Next/Pause/Resume/Stop desktop actions call the `hk-gui` playback
  CLI; `build-deb.sh` rewrites only the binary name in `Exec=` lines
  so the action arguments survive.
- **Autostart:** never shipped system-wide. The per-user XDG entry
  is written by the app on Apply and removed on Stop
  (`docs/LINUX-PARITY.md`).

## Dependencies (declared, not assumed)

Runtime `Depends:` (to be finalised with `dpkg-shlibdeps` in M6):

- `libc6`, `libsqlite3-0` (or bundled SQLite — decide in M1/M6 and
  document; if bundled, drop the dependency honestly)
- GStreamer runtime: `libgstreamer1.0-0`,
  `libgstreamer-plugins-base1.0-0`, plugin sets
  `gstreamer1.0-plugins-base`, `gstreamer1.0-plugins-good`,
  `gstreamer1.0-plugins-bad`, `gstreamer1.0-libav`
- Hardware decode (Recommends, GPU-dependent):
  `gstreamer1.0-vaapi` (Intel/AMD); NVIDIA NVDEC comes via the
  `nvcodec` plugin in `gstreamer1.0-plugins-bad` plus the proprietary
  driver. The app reports the verified decode path; packaging must
  not imply acceleration the machine can't do.
- `gnome-shell` is **not** a hard dependency (the vault/GUI are useful
  without it); use `Recommends: gnome-shell` and let the app explain
  the extension requirement when live apply is attempted.

Build dependencies (CI): Rust stable, `build-essential`, `pkg-config`,
`libsqlite3-dev`, `libgstreamer1.0-dev`,
`libgstreamer-plugins-base1.0-dev`, `libgstreamer-plugins-bad1.0-dev`,
GUI windowing dev packages as in the top-level README.

## Build sketch (M6)

```sh
cargo build --release -p hk-gui -p hk-renderer --features hk-renderer/gstreamer
glib-compile-schemas extension/schemas
cargo deb -p hk-gui --no-build   # or dpkg-deb staging fallback
lintian ../hk-live-wallpaper_*.deb
```

## Acceptance (from ROADMAP M6)

- [ ] Clean-VM install on current Ubuntu LTS and Debian stable.
- [ ] App launches from the desktop file; icon shows; extension is
      listed by `gnome-extensions list` and enables after re-login.
- [ ] Upgrade and `apt remove`/`purge` leave no broken state; user
      vault in the home directory is never touched by packaging.
- [ ] `lintian` clean or every warning explained in the changelog.

Made with ❤️ by HotShells WSP · Website: https://www.hotshells.net
