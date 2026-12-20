# Packaging — Windows (.exe installer)

> Status: **plan for M6**. No installer is produced yet. This document
> is the spec the packaging work will implement and test against.

Made with ❤️ by [HotShells WSP](https://www.hotshells.net)

## Target

Windows 11 (and Windows 10 while it remains supportable), x64 first.
The product is a **native Rust binary** — no WebView, no Electron, no
bundled browser, ever. If an installer technology tries to pull one
in, it is the wrong technology.

## Approach: NSIS or WiX, built in CI

Two credible options; decide in M6 with a spike of each:

| | NSIS | WiX (MSI) |
|---|---|---|
| Output | Single `.exe` installer | `.msi` (can be wrapped in a bootstrapper `.exe`) |
| Scripting | Imperative, flexible | Declarative XML, stricter |
| CI fit | `makensis` on `windows-latest` | WiX toolset on `windows-latest` |
| Uninstall/upgrade | Hand-managed, must be tested | MSI handles upgrade/rollback semantics |
| Enterprise deployment | Weak | Strong (Group Policy, silent MSI) |

Leaning: **WiX/MSI wrapped if needed**, for upgrade/uninstall
correctness; NSIS if MSI friction outweighs the benefit for a
consumer wallpaper app. Either way the installer is built by CI from
a tag — never hand-built on a developer machine for release.

## Installer contents (contract)

```
HK Live Wallpaper Setup
  hk-live-wallpaper.exe        GUI + supervisor (egui/eframe)
  hk-renderer.exe              renderer process (M3/M5+)
  GStreamer runtime            see below
  Start Menu shortcut, optional desktop shortcut
  Uninstaller (Add/Remove Programs entry)
  HKCU autostart entry         opt-in checkbox, default off until M5
                               proves restore-on-login behaviour
```

- Install to `%ProgramFiles%\HotShells WSP\HK Live Wallpaper\`
  (per-machine) with a per-user option if the chosen tool supports
  it cleanly.
- User data (vault, settings) lives in `%APPDATA%\HotShells WSP\`
  and is **never** deleted by uninstall without an explicit,
  unchecked-by-default prompt.
- The live-wallpaper surface is the `WorkerW` host (`hk-host-windows`,
  M5). The installer does not install shell replacements, hooks or
  services.

## GStreamer runtime on Windows

The renderer feature needs GStreamer. Options, in order of preference:

1. **Bundle the required GStreamer MSVC runtime DLLs/plugins** from
   the official GStreamer Windows installers, trimmed to the plugin
   set we actually use, with licences/notices included. Largest
   installer, fewest user surprises.
2. Depend on a separately installed GStreamer and detect it at
   runtime — smaller installer, but "video doesn't play" support
   burden and version drift. Only if (1) proves unworkable.

Build-time: GStreamer MSVC development installer,
`GSTREAMER_1_0_ROOT_MSVC_X86_64` set, `bin` on `PATH`. CI currently
builds/tests `hk-core` + `hk-host-windows` only; adding the renderer
feature to Windows CI is M6 work and must not be faked before then.

Hardware decode on Windows (Media Foundation / D3D11 / NVDEC via
GStreamer plugins) follows the same rule as Linux: verified per
GPU/driver with the M3 method before any claim in the UI or docs.

## Signing & trust

- Authenticode code-signing for the installer and binaries is the
  goal; unsigned builds will trigger SmartScreen warnings, which must
  be documented honestly on the download page until signing lands.
- Release artefacts ship with SHA-256 checksums published alongside.
- No telemetry, no bundled third-party offers, no browser toolbars.
  (Should not need saying; saying it anyway.)

## Acceptance (from ROADMAP M6)

- [ ] Clean-VM install/uninstall on Windows 11; shortcuts work;
      Add/Remove Programs entry is correct.
- [ ] Upgrade install preserves vault/settings; downgrade is refused
      or handled explicitly, never silently corrupting.
- [ ] Silent install switches documented and tested.
- [ ] Uninstall stops the renderer and restores the static wallpaper.
