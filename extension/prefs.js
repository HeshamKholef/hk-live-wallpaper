// HK Live Wallpaper — extension preferences (GNOME 51, Adw).
//
// Made with ❤️ by HotShells WSP — https://www.hotshells.net
//
// Gives Extension Manager a gear icon that can actually launch
// the app (watched-test defect 3, 2026-12-20), shows live
// extension status over D-Bus, and exposes the schema toggles.

import Adw from 'gi://Adw';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Gtk from 'gi://Gtk';

import {ExtensionPreferences} from 'resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js';

const BUS_NAME = 'net.hotshells.HKLiveWallpaper';
const OBJECT_PATH = '/net/hotshells/HKLiveWallpaper';
const INTERFACE_NAME = 'net.hotshells.HKLiveWallpaper';

// Where hk-gui may live, in order: installed location, the
// watched-test bundle, then PATH.
function findGuiBinary() {
    const home = GLib.get_home_dir();
    const candidates = [
        `${home}/.local/bin/hk-gui`,
        `${home}/hk-live-wallpaper-m2/watched-test/hk-gui`,
    ];
    for (const candidate of candidates) {
        if (GLib.file_test(candidate, GLib.FileTest.IS_EXECUTABLE))
            return candidate;
    }
    return GLib.find_program_in_path('hk-gui');
}

export default class HKLiveWallpaperPreferences extends ExtensionPreferences {
    fillPreferencesWindow(window) {
        const settings = this.getSettings();
        const page = new Adw.PreferencesPage({
            title: 'HK Live Wallpaper',
            icon_name: 'preferences-desktop-wallpaper-symbolic',
        });
        window.add(page);

        // --- Launch + status -----------------------------------
        const appGroup = new Adw.PreferencesGroup({
            title: 'Application',
            description: 'The GUI manages your library; playback is owned ' +
                'by a background daemon, so closing the GUI keeps the ' +
                'wallpaper running.',
        });
        page.add(appGroup);

        const statusRow = new Adw.ActionRow({
            title: 'Extension status',
            subtitle: 'Checking…',
        });
        appGroup.add(statusRow);
        this._refreshStatus(statusRow);

        const openRow = new Adw.ActionRow({
            title: 'Open HK Live Wallpaper',
            subtitle: 'Launch the gallery / apply window',
        });
        const openButton = new Gtk.Button({
            label: 'Open',
            valign: Gtk.Align.CENTER,
            css_classes: ['suggested-action'],
        });
        openButton.connect('clicked', () => {
            const binary = findGuiBinary();
            if (!binary) {
                openRow.subtitle = 'hk-gui not found in ~/.local/bin, ' +
                    '~/hk-live-wallpaper-m2/watched-test, or PATH';
                return;
            }
            try {
                Gio.Subprocess.new([binary], Gio.SubprocessFlags.NONE);
                openRow.subtitle = `Launched ${binary}`;
            } catch (e) {
                openRow.subtitle = `Launch failed: ${e.message}`;
            }
        });
        openRow.add_suffix(openButton);
        openRow.activatable_widget = openButton;
        appGroup.add(openRow);

        // --- Behaviour (owned by the app, not this schema) -----
        // Pause/fps policy lives in the vault settings and is
        // enforced by the daemon supervisor; the extension only
        // reports fullscreen and obeys SetPaused. These schema
        // keys are kept for compatibility but are NOT read, so the
        // rows are disabled instead of pretending to control it.
        const behaviourGroup = new Adw.PreferencesGroup({
            title: 'Behaviour',
            description: 'Set in HK Live Wallpaper: Performance page ' +
                '(pause on fullscreen/battery, frame-rate cap). ' +
                'Changes apply to the playing wallpaper immediately.',
        });
        page.add(behaviourGroup);

        const pauseFullscreen = new Adw.SwitchRow({
            title: 'Pause on fullscreen',
            subtitle: 'Pause playback while a fullscreen window covers the monitor',
        });
        pauseFullscreen.sensitive = false;
        behaviourGroup.add(pauseFullscreen);

        const pauseBattery = new Adw.SwitchRow({
            title: 'Pause on battery',
            subtitle: 'Pause playback while running on battery power',
        });
        pauseBattery.sensitive = false;
        behaviourGroup.add(pauseBattery);

        const fpsRow = new Adw.SpinRow({
            title: 'Frame rate cap',
            subtitle: 'Maximum frames per second for live wallpaper playback',
            adjustment: new Gtk.Adjustment({
                lower: 1,
                upper: 60,
                step_increment: 1,
                value: settings.get_int('fps-cap'),
            }),
        });
        fpsRow.sensitive = false;
        behaviourGroup.add(fpsRow);

    }

    _refreshStatus(row) {
        Gio.DBus.session.call(
            BUS_NAME,
            OBJECT_PATH,
            INTERFACE_NAME,
            'Ping',
            null,
            new GLib.VariantType('(ss)'),
            Gio.DBusCallFlags.NONE,
            2000,
            null,
            (connection, result) => {
                try {
                    const [version, shell] =
                        connection.call_finish(result).deep_unpack();
                    row.subtitle =
                        `Extension ${version} on GNOME Shell ${shell} — reachable`;
                } catch (e) {
                    row.subtitle =
                        'Extension not reachable (is it enabled?)';
                }
            });
    }
}
