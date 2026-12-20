#!/bin/sh
# Build hk-live-wallpaper_1.0.0_amd64.deb from release binaries.
# Usage: packaging/linux/build-deb.sh [hk-gui] [hk-renderer] [outdir]
set -eu
GUI="${1:-target/release/hk-gui}"
RENDERER="${2:-target/release/hk-renderer}"
OUT="${3:-dist}"
ROOT="$(mktemp -d)/debroot"
mkdir -p "$ROOT/DEBIAN" "$ROOT/usr/bin" "$ROOT/usr/share/applications" \
  "$ROOT/usr/share/gnome-shell/extensions/hk-live-wallpaper@hotshells.net/schemas" \
  "$ROOT/usr/share/doc/hk-live-wallpaper" "$OUT"
install -m755 "$GUI" "$ROOT/usr/bin/hk-gui"
install -m755 "$RENDERER" "$ROOT/usr/bin/hk-renderer"
cp extension/extension.js extension/geometry.js extension/prefs.js \
  extension/metadata.json \
  "$ROOT/usr/share/gnome-shell/extensions/hk-live-wallpaper@hotshells.net/"
cp extension/schemas/*.xml \
  "$ROOT/usr/share/gnome-shell/extensions/hk-live-wallpaper@hotshells.net/schemas/"
sed 's/^Exec=.*/Exec=hk-gui/; s/^Icon=.*/Icon=preferences-desktop-wallpaper/' \
  packaging/linux/hk-live-wallpaper.desktop \
  > "$ROOT/usr/share/applications/hk-live-wallpaper.desktop"
cp LICENSE README.md "$ROOT/usr/share/doc/hk-live-wallpaper/"
cat > "$ROOT/DEBIAN/control" <<'EOF'
Package: hk-live-wallpaper
Version: 1.0.0
Section: graphics
Priority: optional
Architecture: amd64
Maintainer: HotShells WSP <info@hotshells.net>
Depends: libgtk-4-1, libgstreamer1.0-0, gstreamer1.0-plugins-base, gstreamer1.0-plugins-good, gstreamer1.0-plugins-bad, gstreamer1.0-gtk4, ffmpeg, gnome-shell (>= 45)
Homepage: https://github.com/HeshamKholef/hk-live-wallpaper
Description: Live video and photo wallpaper for GNOME
 HK Live Wallpaper by HotShells WSP: images, GIFs and videos as your
 GNOME desktop wallpaper. Native Rust GUI, GStreamer hardware decode,
 vault with SHA-256 dedupe, playlists, login restore.
 .
 After install: log out and back in, enable the extension
 (gnome-extensions enable hk-live-wallpaper@hotshells.net), then open
 HK Live Wallpaper from the app grid.
EOF
printf '%s\n' '#!/bin/sh' 'set -e' \
  'glib-compile-schemas /usr/share/gnome-shell/extensions/hk-live-wallpaper@hotshells.net/schemas/ 2>/dev/null || true' \
  'echo "HK Live Wallpaper installed. Log out/in, then: gnome-extensions enable hk-live-wallpaper@hotshells.net"' \
  > "$ROOT/DEBIAN/postinst"
chmod 755 "$ROOT/DEBIAN/postinst"
dpkg-deb --build --root-owner-group "$ROOT" "$OUT/hk-live-wallpaper_1.0.0_amd64.deb"
