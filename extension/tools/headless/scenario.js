// What scripts/headless-test.sh checks.
import {check, pidOfService, run, scenario, shell, shot, sleep, until, SANDBOX} from './lib.js';

const VALUES = `return chips().length > 0 && chips().every(t => t !== '–')`;
const DASHES = `return chips().length > 0 && chips().every(t => t === '–')`;
const menuShot = async name => {
    const [x, y, w, h] = await shell(`const a = button.menu.actor; const [x, y] = a.get_transformed_position();
        return [x - 20, 0, a.width + 40, y + a.height + 10].map(Math.round)`);
    await shot(name, x, y, w, h);
};
const setStyle = async dark => {
    run('gsettings', 'set', 'org.gnome.desktop.interface', 'color-scheme', dark ? 'prefer-dark' : 'prefer-light');
    await sleep(700);
};

await scenario([
    ['the shell starts with the extension', () => until('enabled', 30000, 'return !!runtime && !!button')],
    ['leave the overview', () => shell('Main.overview.hide(); return true').then(() => sleep(800))],
    ['pinned values arrive', () => until('values', 8000, VALUES)],
    ['settings of Vitals are taken over', async () => {
        const pinned = await shell(`return runtime.settings.get('pinned')`);
        check(pinned.join() === 'memory.percent,memory.used,cpu.usage,cpu.temperature', pinned.join());
        check(await shell(`return Main.panel._centerBox.contains(button.container)`), 'not in the center');
    }],
    ['the top bar keeps its width', async () => {
        const widths = new Set();
        const texts = new Set();
        for (let i = 0; i < 12; i++) {
            const [width, text] = await shell('return [button.width, chips().join(" ")]');
            widths.add(width);
            texts.add(text);
            await sleep(500);
        }
        check(widths.size === 1, `widths ${[...widths]}`);
        check(texts.size > 1, 'values never changed');
        return `${[...widths][0]} px, ${texts.size} different texts`;
    }],
    ['picture of the top bar', async () => {
        const [x, w] = await shell('return [button.get_transformed_position()[0], button.width].map(Math.round)');
        await shot('panel', Math.max(0, x - 200), 0, w + 400, 40);
    }],
    ['the menu opens with graphs and values', async () => {
        await shell('button.menu.open(); return true');
        await until('sections', 4000, `const v = all(button.menu.box, 'fathom-headline').map(l => l.text);
            return v.length >= 5 && v.every(t => t !== '–') || v`);
        await sleep(12000);
        await menuShot('menu-dark');
        return `${await shell('return runtime.view.views.length')} sections`;
    }],
    ['every section unfolds', async () => {
        const keys = await shell('return runtime.view.views.map(v => v.section.key)');
        for (const key of keys) {
            await shell(`runtime.view.toggle(${JSON.stringify(key)}); return true`);
            await until(`rows of ${key}`, 4000, `const rows = all(button.menu.box, 'fathom-row-value');
                return rows.length > 0 && rows.some(l => l.text !== '–' && l.text !== '')`);
            await sleep(1200);
            await menuShot(`section-${key}`);
            const [height, room] = await shell(`const m = Main.layoutManager.primaryMonitor;
                return [button.menu.actor.height, m.height]`);
            check(height < room, `${key}: ${height} px`);
        }
        await shell(`runtime.view.toggle(${JSON.stringify(keys.at(-1))}); return true`);
        return keys.join(', ');
    }],
    ['a click on a row pins it and unpins it', async () => {
        await shell(`runtime.view.toggle('memory'); return true`);
        const click = `all(button.menu.box, 'fathom-row')[4].emit('clicked', 1); return true`;
        await shell(click);
        await until('five values', 3000, `return chips().length === 5 && chips()[4] !== '–' || chips()`);
        await shell(click);
        await until('four values', 3000, 'return chips().length === 4');
        await shell(`runtime.view.toggle('memory'); return true`);
    }],
    ['light style', async () => {
        await setStyle(false);
        await shell(`runtime.view.toggle('cpu'); return true`);
        await sleep(2500);
        await menuShot('menu-light');
        await setStyle(true);
        await shell(`runtime.view.toggle('cpu'); return true`);
    }],
    ['closing the menu destroys its content', async () => {
        await shell('button.menu.close(); return true');
        await until('empty', 3000, `return runtime.view === null && all(button.menu.box, 'fathom-section').length === 0`);
        await until('slower', 3000, 'return runtime.service.active?.intervalMs === 5000 || runtime.service.active');
    }],
    ['nothing is measured while the top bar is hidden', async () => {
        await shell('Main.layoutManager.panelBox.hide(); return true');
        await until('stopped', 2000, 'return runtime.service.wish === null && runtime.service.active === null');
        await shell('Main.layoutManager.panelBox.show(); return true');
        await until('started again', 3000, 'return runtime.service.active !== null');
    }],
    ['a killed service comes back', async () => {
        const pid = await pidOfService();
        run('kill', '-KILL', `${pid}`);
        await until('loss noticed', 2000, 'return runtime.service.active === null');
        await until('new values', 8000, `return runtime.service.link === 'ready' && runtime.service.active !== null`);
        check(await pidOfService() !== pid, 'same process');
    }],
    ['a hanging service is noticed, the shell goes on', async () => {
        await shell(`runtime.settings.set('panel-interval', 1); return true`);
        await sleep(1500);
        const pid = await pidOfService();
        run('kill', '-STOP', `${pid}`);
        await until('dashes', 15000, DASHES);
        run('kill', '-CONT', `${pid}`);
        await until('values', 25000, VALUES);
    }],
    ['a missing service is explained', async () => {
        const file = `${SANDBOX}/data/dbus-1/services/io.github.hotamago.Fathom.service`;
        run('mv', file, `${SANDBOX}/away`);
        const reload = () => run('busctl', '--user', `--address=${imports.gi.GLib.getenv('DBUS_SESSION_BUS_ADDRESS')}`,
            'call', 'org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus', 'ReloadConfig');
        reload();
        run('kill', '-KILL', `${await pidOfService()}`);
        await until('missing', 10000, `return runtime.service.link === 'missing' || runtime.service.link`);
        await until('dashes', 1000, DASHES);
        await shell('button.menu.open(); return true');
        await until('notice', 2000, `return all(button.menu.box, 'fathom-notice')[0].visible`);
        await sleep(500);
        await menuShot('missing');
        await shell('button.menu.close(); return true');
        run('mv', `${SANDBOX}/away`, file);
        reload();
        await until('back', 35000, VALUES);
    }],
    ['the settings window opens and takes over Vitals again', async () => {
        await shell(`runtime.settings.set('pinned', ['load.1', 'gone.metric', 'memory.used']); return true`);
        await shell('runtime.extension.openPreferences(); return true');
        await until('window', 15000, 'return global.get_window_actors().length > 0');
        await sleep(2500);
        const area = () => shell(`const r = global.get_window_actors().at(-1).meta_window.get_frame_rect();
            return [r.x, r.y, r.width, r.height]`);
        await shot('prefs', ...await area());
        await shell(`runtime.settings.gsettings.reset('pinned');
            runtime.settings.set('vitals-imported', false); return true`);
        await until('Vitals', 3000, `return runtime.settings.get('pinned')[0] === 'memory.percent' && chips().length === 4`);
        await shell('global.get_window_actors().forEach(a => a.meta_window.delete(global.get_current_time())); return true');
        await until('closed', 5000, 'return global.get_window_actors().length === 0');
    }],
    ['switching off and on leaves nothing behind', async () => {
        for (let i = 0; i < 5; i++) {
            run('gnome-extensions', 'disable', 'fathom@hotamago.github.io');
            await until('off', 3000, 'return !button');
            run('gnome-extensions', 'enable', 'fathom@hotamago.github.io');
            await until('on', 5000, 'return !!button');
        }
        await until('values', 8000, VALUES);
    }],
]);
