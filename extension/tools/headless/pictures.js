// Pictures for the readme: FATHOM_SCENARIO=extension/tools/headless/pictures.js scripts/headless-test.sh
import {run, scenario, shell, shot, sleep, until} from './lib.js';

const picture = async name => {
    const [x, y, w, h] = await shell(`const a = button.menu.actor; const [x, y] = a.get_transformed_position();
        return [x - 12, 0, a.width + 24, y + a.height + 12].map(Math.round)`);
    await shot(name, x, y, w, h);
};

await scenario([
    ['start', () => until('running', 30000, 'return !!runtime')],
    ['pictures', async () => {
        await shell(`Main.overview.hide(); runtime.settings.set('size-unit', 'binary'); return true`);
        await sleep(2000);
        await shell('button.menu.open(); return true');
        await sleep(64000);
        await picture('dark');
        await shell(`runtime.view.toggle('cpu'); return true`);
        await sleep(2500);
        await picture('dark-cpu');
        run('gsettings', 'set', 'org.gnome.desktop.interface', 'color-scheme', 'prefer-light');
        await sleep(2500);
        await picture('light-cpu');
        await shell(`runtime.view.toggle('cpu'); return true`);
        await sleep(2500);
        await picture('light');
    }],
]);
