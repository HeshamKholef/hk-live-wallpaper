#!/bin/sh
# HK Live Wallpaper — Linux (GNOME Wayland) installer.
# Installs hk-gui + hk-renderer to ~/.local/bin and the GNOME
# extension to ~/.local/share/gnome-shell/extensions/.
set -eu
cd "$(dirname "$0")"
mkdir -p "$HOME/.local/bin"
install -m 755 hk-gui hk-renderer "$HOME/.local/bin/"
gnome-extensions install --force hk-live-wallpaper@hotshells.net.shell-extension.zip
echo "Installed. Log out/in, then:"
echo "  gnome-extensions enable hk-live-wallpaper@hotshells.net"
echo "  ~/.local/bin/hk-gui"
echo "Runtime deps: GStreamer + gtk4paintablesink (gstreamer1.0-gtk4), GTK4."
