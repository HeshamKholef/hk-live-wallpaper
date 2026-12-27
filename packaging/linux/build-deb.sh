#!/bin/sh
# Build hk-live-wallpaper_2.0.0_amd64.deb from release binaries.
# Usage: packaging/linux/build-deb.sh [hk-gui] [hk-renderer] [outdir]
# Icon source: $HK_ICON_SRC, else the transparent H logo in the
# media library, else the daemon crate's bundled 512px logo.
set -eu
VERSION="2.0.0"
ARCH="$(dpkg --print-architecture 2>/dev/null || echo amd64)"
GUI="${1:-target/release/hk-gui}"
RENDERER="${2:-target/release/hk-renderer}"
OUT="${3:-dist}"
ICON_SRC="${HK_ICON_SRC:-$HOME/workspace/user/media_library/image/logo.png}"
[ -f "$ICON_SRC" ] || ICON_SRC="crates/hk-daemon/assets/hk-logo-512.png"
ROOT="$(mktemp -d)/debroot"
EXT="$ROOT/usr/share/gnome-shell/extensions/hk-live-wallpaper@hotshells.net"
mkdir -p "$ROOT/DEBIAN" "$ROOT/usr/bin" "$ROOT/usr/share/applications" \
  "$EXT/schemas" "$ROOT/usr/share/doc/hk-live-wallpaper" "$OUT"
install -m755 "$GUI" "$ROOT/usr/bin/hk-gui"
install -m755 "$RENDERER" "$ROOT/usr/bin/hk-renderer"
ln -s hk-gui "$ROOT/usr/bin/hk-live-wallpaper"
cp extension/extension.js extension/geometry.js extension/prefs.js \
  extension/metadata.json "$EXT/"
cp extension/schemas/*.xml "$EXT/schemas/"
# Compile the schema now if possible; postinst recompiles on target.
if command -v glib-compile-schemas >/dev/null 2>&1; then
  glib-compile-schemas "$EXT/schemas/" || true
fi
# Desktop file: binary is hk-gui, icon is the packaged hicolor H logo.
sed 's|^Exec=hk-live-wallpaper|Exec=hk-gui|; s/^Icon=.*/Icon=hk-live-wallpaper/' \
  packaging/linux/hk-live-wallpaper.desktop \
  > "$ROOT/usr/share/applications/hk-live-wallpaper.desktop"
chmod 644 "$ROOT/usr/share/applications/hk-live-wallpaper.desktop"
# Hicolor icons from the transparent H logo (all standard sizes).
if command -v python3 >/dev/null 2>&1 && python3 -c 'import PIL' 2>/dev/null; then
  ICON_SRC="$ICON_SRC" ROOT="$ROOT" python3 - <<'PY'
import os
from PIL import Image
src = Image.open(os.environ["ICON_SRC"]).convert("RGBA")
for size in (16, 24, 32, 48, 64, 128, 256):
    d = os.path.join(os.environ["ROOT"], "usr/share/icons/hicolor",
                     f"{size}x{size}", "apps")
    os.makedirs(d, exist_ok=True)
    src.resize((size, size), Image.LANCZOS).save(
        os.path.join(d, "hk-live-wallpaper.png"))
PY
else
  mkdir -p "$ROOT/usr/share/icons/hicolor/256x256/apps"
  install -m644 "$ICON_SRC" \
    "$ROOT/usr/share/icons/hicolor/256x256/apps/hk-live-wallpaper.png"
fi
cp LICENSE README.md docs/LINUX-PARITY.md \
  "$ROOT/usr/share/doc/hk-live-wallpaper/"
cp packaging/linux/README.md \
  "$ROOT/usr/share/doc/hk-live-wallpaper/PACKAGING-linux.md"
# Exact footer in the shipped doc readme (idempotent).
grep -qF 'Made with ❤️ by HotShells WSP · Website: https://www.hotshells.net' \
  "$ROOT/usr/share/doc/hk-live-wallpaper/README.md" || \
  printf '\nMade with ❤️ by HotShells WSP · Website: https://www.hotshells.net\n' \
  >> "$ROOT/usr/share/doc/hk-live-wallpaper/README.md"
cp LICENSE "$ROOT/usr/share/doc/hk-live-wallpaper/copyright"
printf 'hk-live-wallpaper (2.0.0) stable; urgency=medium\n\n  * HK Live Wallpaper v2.0.0 Linux release.\n\n -- HotShells WSP <info@hotshells.net>  Sun, 27 Dec 2026 09:00:00 +0200\n' \
  | gzip -9n > "$ROOT/usr/share/doc/hk-live-wallpaper/changelog.gz"
cat > "$ROOT/DEBIAN/control" <<EOF
Package: hk-live-wallpaper
Version: $VERSION
Section: graphics
Priority: optional
Architecture: $ARCH
Maintainer: HotShells WSP <info@hotshells.net>
Depends: libc6 (>= 2.39), libgcc-s1, libgtk-4-1, libcairo2, libglib2.0-0t64 | libglib2.0-0, libgstreamer1.0-0, libgstreamer-plugins-base1.0-0, gstreamer1.0-plugins-base, gstreamer1.0-plugins-good, gstreamer1.0-plugins-bad, gstreamer1.0-gtk4, gstreamer1.0-libav, ffmpeg, libwayland-client0, libx11-6, libxkbcommon0, libgl1, libegl1
Recommends: gnome-shell (>= 45), gstreamer1.0-vaapi, x11-xserver-utils
Homepage: https://www.hotshells.net
Description: Live video and photo wallpaper for GNOME
 HK Live Wallpaper by HotShells WSP: images, GIFs and videos as your
 GNOME desktop wallpaper. Native Rust GUI, GStreamer hardware decode,
 vault with SHA-256 dedupe, playlists, login restore.
 .
 After install: log out and back in, enable the extension
 (gnome-extensions enable hk-live-wallpaper@hotshells.net), then open
 HK Live Wallpaper from the app grid.
EOF
cat > "$ROOT/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = "configure" ]; then
  glib-compile-schemas /usr/share/gnome-shell/extensions/hk-live-wallpaper@hotshells.net/schemas/ 2>/dev/null || true
  gtk-update-icon-cache -q /usr/share/icons/hicolor 2>/dev/null || true
  update-desktop-database -q /usr/share/applications 2>/dev/null || true
  echo "HK Live Wallpaper installed. Log out/in, then: gnome-extensions enable hk-live-wallpaper@hotshells.net"
fi
exit 0
EOF
chmod 755 "$ROOT/DEBIAN/postinst"
cat > "$ROOT/DEBIAN/postrm" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = "remove" ] || [ "$1" = "purge" ]; then
  gtk-update-icon-cache -q /usr/share/icons/hicolor 2>/dev/null || true
  update-desktop-database -q /usr/share/applications 2>/dev/null || true
fi
exit 0
EOF
chmod 755 "$ROOT/DEBIAN/postrm"
# Normalize perms (build host umask may be 0007; dpkg-deb requires >=0755).
find "$ROOT" -type d -exec chmod 755 {} +
find "$ROOT" -type f -exec chmod 644 {} +
chmod 755 "$ROOT/usr/bin/hk-gui" "$ROOT/usr/bin/hk-renderer" \
  "$ROOT/DEBIAN/postinst" "$ROOT/DEBIAN/postrm"
dpkg-deb --build --root-owner-group "$ROOT" \
  "$OUT/hk-live-wallpaper_${VERSION}_${ARCH}.deb"
echo "Built $OUT/hk-live-wallpaper_${VERSION}_${ARCH}.deb"
