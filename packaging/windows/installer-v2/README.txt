HK Live Wallpaper 2.0.0
========================

A clean live-wallpaper app for Windows by HotShells WSP.
Pick a video, set it as your wallpaper (cover-fit, muted, behind
your desktop icons), and remove it again with one click to restore
your normal desktop.

This 2.0.0 setup installs the verified HK Live Wallpaper app build
(the v8 build tested on the developer's PC, unchanged) with a
proper Windows setup wizard, shortcuts and uninstaller.

WHAT IT DOES
------------
- Browse to any video and its folder becomes your library
  (folder pickers hide files, so picking the video itself is the
  reliable way to choose the library folder).
- Buttons: Set wallpaper / Remove wallpaper.
- The H logo (top-right in the app) opens heshamkholef.com.
- Close hides the app to the system tray; tray Exit quits and
  restores the desktop.
- Optional "Start with Windows" inside the app. If it was already
  on, this setup keeps it on and points it at the new install.

INSTALLING
----------
- Per-user install, no administrator rights needed.
  Default location: %LOCALAPPDATA%\HKLiveWallpaper
  You can choose another folder on the Install Location page.
- Desktop and Start Menu shortcuts ("HK Live Wallpaper", with the
  transparent H icon) are created for your user account.
- Upgrading clean-replaces the old app files in the install
  folder. Do not store your own files in the install folder.
- Your video library is never touched: E:\HKMedia\LiveWallpaper
  (or whatever folder you picked in the app) stays exactly as it is.
- Your settings are kept: %APPDATA%\HKLiveWallpaper\config.txt
  is preserved across install, upgrade and uninstall.
- Silent install (for scripts):  HKLiveWallpaper-Setup-2.0.0.exe /S
  Optional folder, last argument:  ... /S /D=C:\Path\To\Folder
  Silent install does not launch the app when it finishes.

UNINSTALLING
------------
Windows Settings > Apps > Installed apps > HK Live Wallpaper >
Uninstall (or run Uninstall.exe in the install folder).
Uninstall removes the app, its Desktop/Start Menu shortcuts, its
"Start with Windows" entry and its Apps registration. It keeps
your video library (E:\HKMedia\LiveWallpaper) and your settings
(%APPDATA%\HKLiveWallpaper\config.txt) - delete those manually
only if you really want them gone.

PLEASE NOTE
-----------
- This build is not code-signed yet, so Windows SmartScreen may
  warn on first run: choose "More info" -> "Run anyway" if you
  trust this copy from HotShells WSP.
- No telemetry, no bundled offers, no toolbars.

Made with ❤️ by HotShells WSP · Website: https://www.hotshells.net
