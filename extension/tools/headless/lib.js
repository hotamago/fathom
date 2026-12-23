// Helpers for scripts that drive the headless shell from outside.
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

const bus = Gio.DBus.session;
export const OUT = GLib.getenv('FATHOM_TEST_OUT');
export const SANDBOX = GLib.getenv('FATHOM_SANDBOX');
const PRELUDE = `
    const Main = await import('resource:///org/gnome/shell/ui/main.js');
    const {St, Clutter, GLib, Gio, Shell} = imports.gi;
    const uuid = 'fathom@hotamago.github.io';
    const button = Main.panel.statusArea[uuid];
    const runtime = Main.extensionManager.lookup(uuid)?.stateObj?.runtime;
    const all = (root, wanted, found = []) => {
        if (root.has_style_class_name?.(wanted)) found.push(root);
        root.get_children().forEach(child => all(child, wanted, found));
        return found;
    };
    const chips = () => all(button, 'fathom-chip-value').map(l => l.text);
`;

export const sleep = ms => new Promise(resolve => {
    GLib.timeout_add(GLib.PRIORITY_DEFAULT, ms, () => {
        resolve();
        return GLib.SOURCE_REMOVE;
    });
});

export function call(name, path, iface, method, args = null) {
    return new Promise((resolve, reject) => {
        bus.call(name, path, iface, method, args, null, Gio.DBusCallFlags.NO_AUTO_START, 20000, null, (_b, res) => {
            try {
                resolve(bus.call_finish(res).recursiveUnpack());
            } catch (e) {
                reject(e);
            }
        });
    });
}

/** Run code in the shell; it returns something that JSON can hold. */
export async function shell(code) {
    const script = `(async () => {${PRELUDE}\n${code}})()`;
    const [ok, result] = await call('org.gnome.Shell', '/org/gnome/Shell', 'org.gnome.Shell', 'Eval',
        new GLib.Variant('(s)', [script]));
    if (!ok)
        throw new Error(`in the shell: ${result}`);
    return result ? JSON.parse(result) : undefined;
}

export async function until(what, ms, code) {
    const end = GLib.get_monotonic_time() + ms * 1000;
    let last;
    for (;;) {
        try {
            last = await shell(code);
        } catch (e) {
            last = e.message;
        }
        if (last === true)
            return;
        if (GLib.get_monotonic_time() > end)
            throw new Error(`not within ${ms} ms: ${what} (last: ${JSON.stringify(last)})`);
        await sleep(100);
    }
}

export async function shot(name, x, y, width, height) {
    await call('org.gnome.Shell.Screenshot', '/org/gnome/Shell/Screenshot', 'org.gnome.Shell.Screenshot', 'ScreenshotArea',
        new GLib.Variant('(iiiibs)', [x, y, width, height, false, `${OUT}/${name}.png`]));
}

export function run(...argv) {
    const process = Gio.Subprocess.new(argv, Gio.SubprocessFlags.STDOUT_PIPE | Gio.SubprocessFlags.STDERR_MERGE);
    return process.communicate_utf8(null, null)[1].trim();
}

export const pidOfService = async () =>
    (await call('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus', 'GetConnectionUnixProcessID',
        new GLib.Variant('(s)', ['io.github.hotamago.Fathom'])).catch(() => [0]))[0];

/** Run named steps, print a line for each, and exit with 1 when one fails. */
export async function scenario(steps) {
    let failed = 0;
    for (const [name, step] of steps) {
        try {
            const note = await step();
            print(`ok    ${name}${note ? `: ${note}` : ''}`);
        } catch (e) {
            failed++;
            print(`FAIL  ${name}: ${e.message}`);
            // Without the shell the rest would only repeat this error.
            if (e.message.includes('NameHasNoOwner'))
                break;
        }
    }
    print(failed ? `${failed} of ${steps.length} failed` : `all ${steps.length} passed`);
    imports.system.exit(failed ? 1 : 0);
}

export function check(condition, message) {
    if (!condition)
        throw new Error(message);
}
