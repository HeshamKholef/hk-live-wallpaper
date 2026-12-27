# HK Live Wallpaper 2.0.0 — Windows Setup build

NSIS (Modern UI 2) wizard: Welcome → License (agree checkbox) →
Readme → Install Location → Progress → Finish (launch + readme
options), Back/Next throughout. Per-user, no admin
(`RequestExecutionLevel user`, manifest `asInvoker`), default
`%LOCALAPPDATA%\HKLiveWallpaper`, Desktop + Start Menu shortcuts
with the transparent H icon, uninstaller registered in Windows
Settings > Apps (HKCU). Clean-replaces the old install folder;
never touches `E:\HKMedia\LiveWallpaper`; preserves
`%APPDATA%\HKLiveWallpaper\config.txt` and an existing
"Start with Windows" entry (repointed at the new install).

Payload is the verified v8 app build, unchanged:
`HKLiveWallpaper.exe` SHA-256
`a7e135411d4ef4362fc5d0a71d974e31b4842c6aec56d1da43715d6bb3fe9eb9`,
icon `packaging/windows/app-v8/HKLiveWallpaper.ico` SHA-256
`132836aceca00406f82bc7623557ed516488b31c5448b31633c8c24919d01126`.
Note: the app's own in-window label still says "v8"; 2.0.0 is the
setup/release version wrapping that verified build.

## Build

Built 2026-12-27 with MakeNSIS v3.09-4 (Ubuntu noble `nsis`
3.09-4ubuntu1 + `nsis-common`, downloaded and extracted without
sudo; .deb SHA-256 verified against the Ubuntu archive index).

```sh
export NSISDIR=<extracted>/usr/share/nsis
makensis -DPAYLOAD_DIR=<dir with HKLiveWallpaper.exe + HKLiveWallpaper.ico> \
         -DTEXT_DIR=. \
         -DOUTFILE=<path>/HKLiveWallpaper-Setup-2.0.0.exe \
         HKLiveWallpaper.nsi
```

## Use

- Normal: double-click `HKLiveWallpaper-Setup-2.0.0.exe`.
- Silent: `HKLiveWallpaper-Setup-2.0.0.exe /S`
  (optional folder, last argument: `/S /D=C:\Path\To\Folder`;
  silent install does not launch the app).
- Uninstall: Settings > Apps > HK Live Wallpaper, or
  `Uninstall.exe /S` in the install folder. Library + config kept.
- Unsigned build: SmartScreen may warn ("More info" → "Run anyway").

Made with ❤️ by HotShells WSP · Website: https://www.hotshells.net
