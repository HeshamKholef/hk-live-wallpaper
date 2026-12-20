// HK Live Wallpaper — GNOME Shell extension (v9 mechanism change)
//
// Made with ❤️ by HotShells WSP — https://www.hotshells.net
//
// Mechanism (Mabel/Hanabi family, learned from their docs —
// mechanism only, our code): the EXTENSION launches hk-renderer
// via Meta.WaylandClient.new_subprocess and adopts its window as
// a DESKTOP-type toplevel: set_type(DESKTOP),
// hide_from_window_list(), stick(), move_resize_frame(monitor),
// lower(), reapplied on shown. The window itself IS the desktop
// layer. No reparenting into _backgroundGroup, no Clutter.Clone
// on the primary monitor, no focus-clear polling loop — that
// architecture froze presentation on window open/switch three
// times (v6 clone tearing, v7 offload stall, v8 BGRA freeze,
// watched tests 2026-12-20) and is deleted, not patched.
//
// Lifecycle: daemon/GUI sends an assignment over D-Bus
// (ApplyVideo); the extension owns the renderer process, its
// stdin control pipe, stdout health lines and the crash breaker
// (respawn max 3 in 60 s, then the still frame stays). GUI close
// (X) touches nothing here. Stop (ClearWallpaper) kills the
// renderer and restores the user's GNOME wallpaper. Extension
// disable (lock/blank) kills the renderer but keeps the still
// frame for the lock screen; the daemon re-applies on unlock
// via its restore request / next Apply.
//
// No decoding inside the shell, ever.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as Config from 'resource:///org/gnome/shell/misc/config.js';

import {isStillImagePath} from './geometry.js';

const BUS_NAME = 'net.hotshells.HKLiveWallpaper';
const OBJECT_PATH = '/net/hotshells/HKLiveWallpaper';
const INTERFACE_NAME = 'net.hotshells.HKLiveWallpaper';
const EXTENSION_VERSION = '0.4.0-v9';
const TITLE_PREFIX = 'hk-live-wallpaper-';
const MAX_RESTARTS = 3;
const RESTART_WINDOW_MS = 60_000;

const INTERFACE_XML = `
<node>
  <interface name="${INTERFACE_NAME}">
    <method name="Ping">
      <arg type="s" direction="out" name="version"/>
      <arg type="s" direction="out" name="shell_version"/>
    </method>
    <method name="ApplyVideo">
      <arg type="s" direction="in" name="media_path"/>
      <arg type="s" direction="in" name="renderer_bin"/>
      <arg type="i" direction="in" name="fps_cap"/>
      <arg type="i" direction="in" name="monitor"/>
      <arg type="s" direction="in" name="still_frame_path"/>
    </method>
    <method name="SetWallpaper">
      <arg type="s" direction="in" name="media_path"/>
      <arg type="s" direction="in" name="fit_mode"/>
      <arg type="i" direction="in" name="monitor"/>
    </method>
    <method name="SetStillFrame">
      <arg type="s" direction="in" name="frame_path"/>
    </method>
    <method name="ClearWallpaper">
      <arg type="i" direction="in" name="monitor"/>
    </method>
    <method name="SetPaused">
      <arg type="b" direction="in" name="paused"/>
      <arg type="s" direction="in" name="reason"/>
    </method>
    <method name="GetStatus">
      <arg type="s" direction="out" name="status_json"/>
    </method>
    <signal name="MonitorsChanged"/>
    <signal name="FullscreenChanged">
      <arg type="b" name="fullscreen"/>
    </signal>
    <signal name="Error">
      <arg type="s" name="message"/>
    </signal>
  </interface>
</node>`;

function log(message) {
    console.log(`[hk-live-wallpaper] ${message}`);
}

function logError(message, error = null) {
    console.error(`[hk-live-wallpaper] ${message}${error ? `: ${error}` : ''}`);
}

class WallpaperService {
    constructor(extension) {
        this._extension = extension;
        this._impl = null;
    }

    Ping() {
        let shellVersion = 'unknown';
        try {
            shellVersion = String(Config.PACKAGE_VERSION ?? 'unknown');
        } catch (e) {
            logError('Ping: shell version unavailable', e);
        }
        log(`Ping -> version=${EXTENSION_VERSION} shell=${shellVersion}`);
        return [EXTENSION_VERSION, shellVersion];
    }

    ApplyVideo(mediaPath, rendererBin, fpsCap, monitor, stillFramePath) {
        this._extension.applyVideo(
            mediaPath, rendererBin, fpsCap, monitor, stillFramePath);
    }

    SetWallpaper(mediaPath, fitMode, monitor) {
        this._extension.setWallpaper(mediaPath, fitMode, monitor);
    }

    SetStillFrame(framePath) {
        this._extension.setStillFrame(framePath);
    }

    ClearWallpaper(monitor) {
        this._extension.clearWallpaper(monitor);
    }

    SetPaused(paused, reason) {
        this._extension.setPaused(paused, reason);
    }

    GetStatus() {
        return JSON.stringify(this._extension.status());
    }
}

export default class HKLiveWallpaperExtension extends Extension {
    enable() {
        const waylandClient =
            typeof Meta.WaylandClient?.new_subprocess === 'function';
        log(`enable() — v9 DESKTOP-window mechanism ` +
            `(WaylandClient available: ${waylandClient})`);
        this._state = {
            mediaPath: '',
            monitor: -1,
            paused: false,
            pauseReason: '',
            lastError: '',
            fullscreen: false,
            rendererState: 'idle', // idle|starting|playing|paused|dead|breaker
            decodePath: '',
            restarts: 0,
        };
        this._assignment = null; // {media, bin, fpsCap, monitor}
        this._client = null; // Meta.WaylandClient
        this._proc = null; // Gio.Subprocess
        this._stdin = null; // Gio.OutputStream
        this._window = null; // adopted Meta.Window
        this._windowSignals = [];
        this._signalIds = [];
        this._restartTimes = [];
        this._restartTimeoutId = 0;
        this._unredirectHeld = false;
        this._restackLaterId = 0;
        this._lastFocusWindow = null;
        this._stopping = false;
        this._service = new WallpaperService(this);
        this._dbusImpl = null;
        this._busOwnerId = 0;

        this._exportDbus();
        this._connectShellSignals();
    }

    disable() {
        log('disable() — stopping renderer, removing D-Bus service');
        let locked = false;
        try { locked = Boolean(Main.sessionMode?.isLocked); } catch (e) { /* guard */ }
        this._stopping = true;
        this._killRenderer();
        this._assignment = null;
        if (!locked)
            this._restoreUserWallpaper();
        this._releaseUnredirect();
        if (this._restartTimeoutId) {
            GLib.source_remove(this._restartTimeoutId);
            this._restartTimeoutId = 0;
        }
        if (this._restackLaterId) {
            try {
                global.compositor.get_laters().remove(this._restackLaterId);
            } catch (e) { /* guard */ }
            this._restackLaterId = 0;
        }
        for (const [object, id] of this._signalIds ?? []) {
            try { object.disconnect(id); } catch (e) { logError('disconnect failed', e); }
        }
        this._signalIds = [];
        this._disconnectWindowSignals();
        this._window = null;
        this._unexportDbus();
        this._service = null;
        this._state = null;
    }

    // --- Shell signal wiring ----------------------------------------

    _connect(object, signal, handler) {
        try {
            const id = object.connect(signal, handler);
            this._signalIds.push([object, id]);
        } catch (e) {
            logError(`connect ${signal} failed`, e);
            this._state.lastError = `connect ${signal}: ${e}`;
        }
    }

    _connectShellSignals() {
        // Adopt renderer windows we launched (owns_window), and
        // watch foreign DESKTOP windows (desktop-icons/DING) for
        // the stacking guard.
        this._connect(global.display, 'window-created',
            (_display, win) => this._onWindowCreated(win));
        this._connect(global.display, 'restacked',
            () => this._updateUnredirect());
        this._connect(global.display, 'notify::focus-window',
            () => this._onFocusChanged());
        this._connect(Main.layoutManager, 'monitors-changed', () => {
            log('monitors-changed: refitting renderer window');
            if (this._window)
                this._fitWindow(this._window);
            this._updateUnredirect();
            this._emitSignal('MonitorsChanged', null);
        });
        // Fullscreen detection for pause policy: in-fullscreen
        // signal per monitor, no polling loop.
        try {
            const id = global.display.connect('in-fullscreen-changed',
                () => this._updateFullscreen());
            this._signalIds.push([global.display, id]);
        } catch (e) {
            logError('in-fullscreen-changed unavailable (pause-on-fullscreen off)', e);
        }
    }

    _updateFullscreen() {
        let fullscreen = false;
        try {
            for (const actor of global.get_window_actors()) {
                const win = actor.get_meta_window();
                if (win && win !== this._window && win.is_fullscreen?.()) {
                    fullscreen = true;
                    break;
                }
            }
        } catch (e) {
            logError('fullscreen check failed', e);
        }
        if (fullscreen !== this._state.fullscreen) {
            this._state.fullscreen = fullscreen;
            log(`fullscreen changed: ${fullscreen}`);
            this._emitSignal('FullscreenChanged',
                new GLib.Variant('(b)', [fullscreen]));
        }
    }

    // Focus safeguard, event-driven only (no polling/clear loop):
    // Mutter may focus the DESKTOP window as fallback when no
    // other window can take focus. Give focus back to the
    // previous window if it is a real candidate on this
    // workspace; otherwise clear the fallback focus once.
    _onFocusChanged() {
        const focused = global.display.focus_window;
        if (focused && focused !== this._window) {
            this._lastFocusWindow = focused;
            return;
        }
        if (!focused || focused !== this._window)
            return;
        const time = global.get_current_time();
        const last = this._lastFocusWindow;
        try {
            const active = global.workspace_manager.get_active_workspace();
            if (last && last.located_on_workspace(active) &&
                last.showing_on_its_workspace()) {
                log('renderer got focus; restoring previous window focus');
                last.activate(time);
            }
            if (global.display.focus_window === focused) {
                log('renderer got fallback focus; clearing it once');
                global.display.unset_input_focus(time);
            }
        } catch (e) {
            logError('focus safeguard failed', e);
        }
    }

    // --- D-Bus -------------------------------------------------------

    _exportDbus() {
        try {
            this._dbusImpl = Gio.DBusExportedObject.wrapJSObject(
                INTERFACE_XML, this._service);
            this._service._impl = this._dbusImpl;
            this._busOwnerId = Gio.bus_own_name(
                Gio.BusType.SESSION,
                BUS_NAME,
                Gio.BusNameOwnerFlags.NONE,
                (connection, _name) => {
                    try {
                        this._dbusImpl.export(connection, OBJECT_PATH);
                        log(`D-Bus exported at ${OBJECT_PATH} (${BUS_NAME})`);
                    } catch (e) {
                        logError('D-Bus export failed', e);
                        this._state.lastError = `dbus export: ${e}`;
                    }
                },
                (_connection, name) => log(`D-Bus name acquired: ${name}`),
                (_connection, name) => {
                    logError(`D-Bus name lost: ${name} (another instance?)`);
                    this._state.lastError = `dbus name lost: ${name}`;
                });
        } catch (e) {
            logError('D-Bus setup failed; extension continues without it', e);
            if (this._state)
                this._state.lastError = `dbus setup: ${e}`;
        }
    }

    _unexportDbus() {
        try { this._dbusImpl?.unexport(); } catch (e) { logError('unexport failed', e); }
        this._dbusImpl = null;
        if (this._busOwnerId) {
            try { Gio.bus_unown_name(this._busOwnerId); } catch (e) { logError('unown failed', e); }
            this._busOwnerId = 0;
        }
    }

    _emitSignal(name, variant) {
        try { this._dbusImpl?.emit_signal(name, variant); } catch (e) {
            logError(`emit_signal ${name} failed`, e);
        }
    }

    _fail(message) {
        this._state.lastError = message;
        logError(message);
        this._emitSignal('Error', new GLib.Variant('(s)', [message]));
    }

    // --- Public operations (D-Bus) -----------------------------------

    applyVideo(mediaPath, rendererBin, fpsCap, monitor, stillFramePath) {
        if (typeof mediaPath !== 'string' || !mediaPath.startsWith('/'))
            throw new Error('ApplyVideo: media_path must be an absolute path');
        if (typeof rendererBin !== 'string' || rendererBin.length === 0)
            throw new Error('ApplyVideo: renderer_bin must be non-empty');
        log(`ApplyVideo: path=${mediaPath} bin=${rendererBin} ` +
            `fps=${fpsCap} monitor=${monitor}`);
        this._stopping = false;
        this._restartTimes = [];
        this._state.restarts = 0;
        this._state.mediaPath = mediaPath;
        this._state.monitor = monitor;
        this._state.lastError = '';
        this._persistSettings(mediaPath, true);
        if (stillFramePath)
            this.setStillFrame(stillFramePath);

        const sameRenderer = this._proc &&
            this._assignment?.bin === rendererBin &&
            this._assignment?.monitor === monitor &&
            this._assignment?.fpsCap === fpsCap;
        this._assignment = {media: mediaPath, bin: rendererBin, fpsCap, monitor};
        if (sameRenderer) {
            // Switch in place: renderer frame-holds the last frame
            // while the new pipeline prerolls (no black flash).
            log('ApplyVideo: loading in live renderer');
            this._sendCommand({cmd: 'load', path: mediaPath});
            return;
        }
        this._killRenderer();
        this._spawnRenderer();
    }

    setWallpaper(mediaPath, _fitMode, monitor) {
        // Photo path: one standard cover-fit via the GNOME
        // wallpaper itself (picture-options=zoom). No actor, no
        // clone, no Cairo sides. Video must come via ApplyVideo.
        if (typeof mediaPath !== 'string' || !mediaPath.startsWith('/'))
            throw new Error('SetWallpaper: media_path must be an absolute path');
        log(`SetWallpaper: path=${mediaPath} monitor=${monitor}`);
        this._state.mediaPath = mediaPath;
        this._state.monitor = monitor;
        this._persistSettings(mediaPath, true);
        if (isStillImagePath(mediaPath)) {
            this._stopping = true;
            this._killRenderer();
            this._assignment = null;
            this._state.rendererState = 'idle';
            this.setStillFrame(mediaPath);
        }
    }

    clearWallpaper(monitor) {
        log(`ClearWallpaper: monitor=${monitor}`);
        this._stopping = true;
        this._killRenderer();
        this._assignment = null;
        this._state.mediaPath = '';
        this._state.rendererState = 'idle';
        this._state.paused = false;
        this._restoreUserWallpaper();
        this._releaseUnredirect();
        this._persistSettings('', false);
    }

    setPaused(paused, reason) {
        log(`SetPaused: paused=${paused} reason=${reason}`);
        this._state.paused = Boolean(paused);
        this._state.pauseReason = String(reason ?? '');
        if (this._proc)
            this._sendCommand({cmd: paused ? 'pause' : 'resume'});
    }

    status() {
        const state = this._state;
        let rect = null;
        try {
            if (this._window) {
                const frame = this._window.get_frame_rect();
                rect = {x: frame.x, y: frame.y, width: frame.width, height: frame.height};
            }
        } catch (e) { /* guard */ }
        return {
            version: EXTENSION_VERSION,
            rendering: Boolean(this._window) &&
                (state.rendererState === 'playing' ||
                 state.rendererState === 'paused' ||
                 state.rendererState === 'starting'),
            mediaPath: state.mediaPath,
            monitor: state.monitor,
            paused: state.paused,
            pauseReason: state.pauseReason,
            fullscreen: state.fullscreen,
            rendererState: state.rendererState,
            rendererPid: this._proc
                ? Number(this._proc.get_identifier()) : null,
            decodePath: state.decodePath,
            restarts: state.restarts,
            sourceTitle: this._window?.get_title() ?? '',
            sourceRect: rect,
            monitors: Main.layoutManager?.monitors?.length ?? 0,
            waylandClientAvailable:
                typeof Meta.WaylandClient?.new_subprocess === 'function',
            lastError: state.lastError,
        };
    }

    _persistSettings(mediaPath, enabled) {
        try {
            const settings = this.getSettings();
            settings.set_string('media-path', mediaPath);
            settings.set_boolean('enabled', enabled);
        } catch (e) {
            logError('persist settings failed', e);
        }
    }

    // --- Renderer process (extension-owned) --------------------------

    _monitorGeometry(monitor) {
        const monitors = Main.layoutManager?.monitors ?? [];
        if (monitors.length === 0)
            return null;
        const index = monitor >= 0 && monitor < monitors.length
            ? monitor
            : (Main.layoutManager?.primaryIndex ?? 0);
        const m = monitors[index];
        return {index, x: m.x, y: m.y, width: m.width, height: m.height};
    }

    _spawnRenderer() {
        const assignment = this._assignment;
        if (!assignment || this._stopping)
            return;
        if (typeof Meta.WaylandClient?.new_subprocess !== 'function') {
            this._fail('Meta.WaylandClient.new_subprocess unavailable; ' +
                'live wallpaper disabled, still frame remains');
            this._state.rendererState = 'dead';
            return;
        }
        const geo = this._monitorGeometry(assignment.monitor);
        if (!geo) {
            this._fail('no monitors available for renderer');
            return;
        }
        const argv = [
            assignment.bin,
            '--media', assignment.media,
            '--loop',
            '--fps-cap', String(assignment.fpsCap || 30),
            '--width', String(geo.width),
            '--height', String(geo.height),
            '--sink', 'gtk4',
            '--title', `${TITLE_PREFIX}${geo.index}`,
            '--monitor', String(geo.index),
        ];
        const launcher = new Gio.SubprocessLauncher({
            flags: Gio.SubprocessFlags.STDIN_PIPE |
                Gio.SubprocessFlags.STDOUT_PIPE |
                Gio.SubprocessFlags.STDERR_PIPE,
        });
        // GSK Vulkan segfaults on NVIDIA; force GL unless user set it.
        if (!GLib.getenv('GSK_RENDERER'))
            launcher.setenv('GSK_RENDERER', 'gl', true);
        let client;
        try {
            client = Meta.WaylandClient.new_subprocess(
                global.context, launcher, argv);
        } catch (e) {
            this._fail(`WaylandClient spawn failed: ${e}`);
            this._state.rendererState = 'dead';
            return;
        } finally {
            // Parent copy of the client socket must close at once,
            // or Mutter never sees the renderer hang up on death.
            try { launcher.close(); } catch (e) { /* guard */ }
        }
        this._client = client;
        this._proc = client.get_subprocess();
        this._stdin = this._proc.get_stdin_pipe();
        this._state.rendererState = 'starting';
        log(`renderer spawned via WaylandClient pid=` +
            `${this._proc.get_identifier()} title=${TITLE_PREFIX}${geo.index}`);
        this._readHealthLines(this._proc.get_stdout_pipe());
        this._readStderrLines(this._proc.get_stderr_pipe());
        const proc = this._proc;
        proc.wait_async(null, (_p, res) => {
            try { proc.wait_finish(res); } catch (e) { logError('wait_finish failed', e); }
            this._onRendererExited(proc);
        });
        if (this._state.paused)
            this._sendCommand({cmd: 'pause'});
    }

    _readHealthLines(stream) {
        if (!stream)
            return;
        const reader = new Gio.DataInputStream({base_stream: stream});
        const readNext = () => {
            reader.read_line_async(GLib.PRIORITY_DEFAULT, null, (_s, res) => {
                let line = null;
                try {
                    [line] = reader.read_line_finish_utf8(res);
                } catch (e) { /* stream closed */ }
                if (line === null)
                    return;
                this._onHealthLine(line);
                readNext();
            });
        };
        readNext();
    }

    _readStderrLines(stream) {
        if (!stream)
            return;
        const reader = new Gio.DataInputStream({base_stream: stream});
        const readNext = () => {
            reader.read_line_async(GLib.PRIORITY_DEFAULT, null, (_s, res) => {
                let line = null;
                try {
                    [line] = reader.read_line_finish_utf8(res);
                } catch (e) { /* stream closed */ }
                if (line === null)
                    return;
                log(`renderer stderr: ${line}`);
                readNext();
            });
        };
        readNext();
    }

    _onHealthLine(line) {
        let value;
        try {
            value = JSON.parse(line);
        } catch (e) {
            log(`renderer: ${line}`);
            return;
        }
        const state = value.state;
        if (state === 'playing' || state === 'paused') {
            if (this._state.rendererState !== state)
                log(`renderer ${state} decode=${value.decode_path ?? '?'}`);
            this._state.rendererState = state;
            if (value.decode_path && value.decode_path !== 'unknown')
                this._state.decodePath = value.decode_path;
        } else if (state === 'error') {
            this._fail(`renderer error: ${value.detail ?? line}`);
        }
    }

    _sendCommand(command) {
        if (!this._stdin)
            return;
        try {
            const bytes = new TextEncoder().encode(`${JSON.stringify(command)}\n`);
            this._stdin.write_bytes_async(
                new GLib.Bytes(bytes), GLib.PRIORITY_DEFAULT, null,
                (_s, res) => {
                    try { this._stdin.write_bytes_finish(res); } catch (e) {
                        logError('renderer stdin write failed', e);
                    }
                });
        } catch (e) {
            logError('renderer command failed', e);
        }
    }

    _onRendererExited(proc) {
        if (proc !== this._proc)
            return; // superseded by a newer spawn / intentional kill
        const status = proc.get_if_signaled()
            ? `signal ${proc.get_term_sig()}`
            : `exit ${proc.get_exit_status()}`;
        this._proc = null;
        this._client = null;
        this._stdin = null;
        this._disconnectWindowSignals();
        this._window = null;
        this._releaseUnredirect();
        if (this._stopping || !this._assignment) {
            log(`renderer exited (${status}); intentional stop`);
            this._state.rendererState = 'idle';
            return;
        }
        // Crash breaker: max 3 respawns in 60 s, then give up and
        // keep the still frame as the wallpaper.
        const now = Date.now();
        this._restartTimes = this._restartTimes.filter(
            t => now - t < RESTART_WINDOW_MS);
        if (this._restartTimes.length >= MAX_RESTARTS) {
            this._state.rendererState = 'breaker';
            this._fail(`renderer exited (${status}); breaker tripped ` +
                `(${MAX_RESTARTS} restarts in 60s), still frame remains`);
            return;
        }
        this._restartTimes.push(now);
        this._state.restarts = this._restartTimes.length;
        this._state.rendererState = 'dead';
        const backoffMs = 1000 * this._restartTimes.length;
        logError(`renderer exited (${status}); respawn ` +
            `${this._restartTimes.length}/${MAX_RESTARTS} in ${backoffMs}ms`);
        this._emitSignal('Error', new GLib.Variant('(s)',
            [`renderer exited (${status}); respawning`]));
        this._restartTimeoutId = GLib.timeout_add(
            GLib.PRIORITY_DEFAULT, backoffMs, () => {
                this._restartTimeoutId = 0;
                this._spawnRenderer();
                return GLib.SOURCE_REMOVE;
            });
    }

    _killRenderer() {
        if (this._restartTimeoutId) {
            GLib.source_remove(this._restartTimeoutId);
            this._restartTimeoutId = 0;
        }
        const proc = this._proc;
        this._proc = null;
        this._client = null;
        this._stdin = null;
        this._disconnectWindowSignals();
        this._window = null;
        this._releaseUnredirect();
        if (proc) {
            try { proc.force_exit(); } catch (e) { logError('force_exit failed', e); }
        }
    }

    // --- Window adoption (DESKTOP toplevel) --------------------------

    _onWindowCreated(win) {
        try {
            if (this._client?.owns_window(win)) {
                this._adoptWhenTitled(win);
                return;
            }
            this._watchForeignDesktop(win);
        } catch (e) {
            logError('window-created handling failed', e);
        }
    }

    _adoptWhenTitled(win) {
        const title = win.get_title() ?? '';
        if (title.startsWith(TITLE_PREFIX)) {
            this._adoptWindow(win);
            return;
        }
        // Title may arrive after window-created on Wayland.
        const id = win.connect('notify::title', () => {
            if ((win.get_title() ?? '').startsWith(TITLE_PREFIX)) {
                try { win.disconnect(id); } catch (e) { /* guard */ }
                this._adoptWindow(win);
            }
        });
        this._signalIds.push([win, id]);
    }

    _adoptWindow(win) {
        this._disconnectWindowSignals();
        this._window = win;
        const adopt = () => {
            try {
                win.set_type(Meta.WindowType.DESKTOP);
                win.hide_from_window_list();
                win.stick();
                this._fitWindow(win);
            } catch (e) {
                logError('window adoption failed', e);
            }
        };
        adopt();
        // Some properties only take effect once shown; reapply.
        const shownId = win.connect('shown', adopt);
        const unmanagedId = win.connect('unmanaged', () => {
            if (this._window === win) {
                this._window = null;
                this._releaseUnredirect();
            }
        });
        this._windowSignals = [[win, shownId], [win, unmanagedId]];
        log(`renderer window adopted as DESKTOP: '${win.get_title()}'`);
        this._updateUnredirect();
        this._keepBelowDesktopWindows();
    }

    _disconnectWindowSignals() {
        for (const [object, id] of this._windowSignals ?? []) {
            try { object.disconnect(id); } catch (e) { /* guard */ }
        }
        this._windowSignals = [];
    }

    _fitWindow(win) {
        const geo = this._monitorGeometry(this._assignment?.monitor ?? -1);
        if (!geo)
            return;
        try {
            win.move_resize_frame(false, geo.x, geo.y, geo.width, geo.height);
            win.lower();
        } catch (e) {
            logError('move_resize_frame/lower failed', e);
        }
    }

    // Desktop-icons (DING) owns a DESKTOP window too and lowers it
    // on desktop click, which would put video over icons. Answer
    // on `raised` via a Later before SYNC_STACK (restacked is one
    // frame too late), and only lower ours if a foreign DESKTOP
    // window is actually below it (unconditional lower can loop).
    _watchForeignDesktop(win) {
        const id = win.connect('raised', () => {
            try {
                if (this._restackLaterId ||
                    win.get_window_type() !== Meta.WindowType.DESKTOP)
                    return;
                this._restackLaterId = global.compositor.get_laters().add(
                    Meta.LaterType.CHECK_FULLSCREEN, () => {
                        this._restackLaterId = 0;
                        this._keepBelowDesktopWindows();
                        return GLib.SOURCE_REMOVE;
                    });
            } catch (e) {
                logError('DING guard failed', e);
            }
        });
        const unmanagedId = win.connect('unmanaged', () => {
            for (const [object, sid] of [[win, id], [win, unmanagedId]]) {
                try { object.disconnect(sid); } catch (e) { /* guard */ }
            }
        });
        this._signalIds.push([win, id], [win, unmanagedId]);
    }

    _keepBelowDesktopWindows() {
        if (!this._window)
            return;
        try {
            const stack = global.display.sort_windows_by_stacking(
                global.display.list_all_windows());
            let foreignBelow = false;
            for (const win of stack) {
                if (win === this._window) {
                    if (foreignBelow) {
                        win.lower();
                        log('re-lowered renderer below desktop-icons window');
                    }
                } else if (win.get_window_type() === Meta.WindowType.DESKTOP) {
                    foreignBelow = true;
                }
            }
        } catch (e) {
            logError('keep-below-desktop check failed', e);
        }
    }

    // Direct scanout of a topmost opaque monitor-sized window
    // stops Mutter compositing the panel over it. Hold exactly
    // one disable_unredirect only while the renderer is the
    // topmost showing window on the primary monitor.
    _updateUnredirect() {
        let want = false;
        try {
            if (this._window) {
                const primary = global.display.get_primary_monitor();
                const active = global.workspace_manager.get_active_workspace();
                const stack = global.display.sort_windows_by_stacking(
                    global.display.list_all_windows());
                for (let i = stack.length - 1; i >= 0; i--) {
                    const win = stack[i];
                    if (win.is_override_redirect() ||
                        win.get_monitor() !== primary ||
                        !win.located_on_workspace(active) ||
                        !win.showing_on_its_workspace())
                        continue;
                    want = win === this._window;
                    break;
                }
            }
        } catch (e) {
            logError('topmost check failed', e);
        }
        if (want === this._unredirectHeld)
            return;
        try {
            if (want) {
                global.compositor.disable_unredirect();
                log('disable_unredirect held (renderer topmost primary)');
            } else {
                global.compositor.enable_unredirect();
                log('unredirect released');
            }
            this._unredirectHeld = want;
        } catch (e) {
            logError('unredirect toggle failed', e);
        }
    }

    _releaseUnredirect() {
        if (!this._unredirectHeld)
            return;
        try {
            global.compositor.enable_unredirect();
            log('unredirect released');
        } catch (e) {
            logError('enable_unredirect failed', e);
        }
        this._unredirectHeld = false;
    }

    // --- Still-frame GNOME wallpaper fallback ------------------------
    // Middle frame (or photo) becomes the GNOME wallpaper UNDER
    // the live DESKTOP window: overview/lock/crash/breaker show
    // it, never black. User values saved; restored per-key only
    // if the key still holds ours (user change wins). One
    // GSettings transaction (separate writes leak shell GTT).

    setStillFrame(framePath) {
        if (typeof framePath !== 'string' || !framePath.startsWith('/'))
            throw new Error('SetStillFrame: frame_path must be absolute');
        const bg = new Gio.Settings({schema_id: 'org.gnome.desktop.background'});
        const ours = this.getSettings();
        const uri = `file://${framePath}`;
        try {
            const cur = bg.get_string('picture-uri');
            const prevOurs = ours.get_string('still-frame-path');
            if (!prevOurs || cur !== `file://${prevOurs}`) {
                ours.set_string('saved-picture-uri', cur);
                ours.set_string('saved-picture-uri-dark',
                    bg.get_string('picture-uri-dark'));
                ours.set_string('saved-picture-options',
                    bg.get_string('picture-options'));
            }
            ours.set_string('still-frame-path', framePath);
            bg.delay();
            if (bg.get_string('picture-uri') !== uri)
                bg.set_string('picture-uri', uri);
            if (bg.get_string('picture-uri-dark') !== uri)
                bg.set_string('picture-uri-dark', uri);
            if (bg.get_string('picture-options') !== 'zoom')
                bg.set_string('picture-options', 'zoom');
            bg.apply();
            log(`still frame set as GNOME wallpaper: ${framePath}`);
        } catch (e) {
            this._fail(`SetStillFrame failed: ${e}`);
        }
    }

    _restoreUserWallpaper() {
        try {
            const ours = this.getSettings();
            const frame = ours.get_string('still-frame-path');
            if (!frame)
                return;
            const bg = new Gio.Settings({schema_id: 'org.gnome.desktop.background'});
            const uri = `file://${frame}`;
            bg.delay();
            if (bg.get_string('picture-uri') === uri &&
                ours.get_string('saved-picture-uri'))
                bg.set_string('picture-uri', ours.get_string('saved-picture-uri'));
            if (bg.get_string('picture-uri-dark') === uri &&
                ours.get_string('saved-picture-uri-dark'))
                bg.set_string('saved-picture-uri-dark',
                    ours.get_string('saved-picture-uri-dark'));
            if (ours.get_string('saved-picture-options'))
                bg.set_string('picture-options',
                    ours.get_string('saved-picture-options'));
            bg.apply();
            ours.set_string('still-frame-path', '');
            log('user wallpaper restored from still-frame fallback');
        } catch (e) {
            logError('restore user wallpaper failed', e);
        }
    }
}
