HK Live Wallpaper v4 - HotShells
================================

New in v4: brand-new dark studio gallery (egui), replacing the broken
v3 GDI window (white background / blank thumbnails / missing labels).
Same engine: video behind your icons, cover-fit, muted, instant
restore, tray, pause on fullscreen (screenshot tool never pauses).

INSTALL
1. Unzip anywhere.
2. Double-click Install-HKLiveWallpaper.bat
   - Clean-replaces any old version (kills it, removes old install,
     Desktop + Start Menu shortcuts and autostart entry).
   - Keeps your library (E:\HKMedia\LiveWallpaper) and your settings
     (%APPDATA%\HKLiveWallpaper\config.txt).
   - Verifies shortcut + exe lines at the end, then launches v4.
3. SmartScreen note: the exe is unsigned, so Windows may show
   "Windows protected your PC". Click "More info" -> "Run anyway".
   That is expected for unsigned indie apps; the SHA-256 in
   SHA256SUMS.txt lets you verify the file matches this package.

USE
- Double-click a card (or select + Play) to play behind icons.
- Next / Stop (Stop restores your static wallpaper instantly).
- Browse picks the library folder; Refresh rescans it.
- Close button hides to tray (wallpaper keeps playing).
  Tray right-click: Open / Play / Next / Stop / Exit.
- "Start with Windows" is opt-in; "Pause on fullscreen" debounced.
- Logs button opens %APPDATA%\HKLiveWallpaper (app.log).

UNINSTALL
Run Uninstall-HKLiveWallpaper.bat (also copied into the install
folder). Removes app + shortcuts + autostart, verifies each.
Library and config are kept; delete them manually if you want.

Made with love by HotShells WSP - https://www.hotshells.net
Studio UI style adapted from M7Wall (MIT) - see THIRD-PARTY-NOTICES.md
