import Gio from 'gi://Gio';
import Shell from 'gi://Shell';

import type {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as BoxPointer from 'resource:///org/gnome/shell/ui/boxpointer.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {attempt, reportError} from './core/guard.ts';
import {log, setDebugLogging} from './core/log.ts';
import type {Scope} from './core/scope.ts';
import {Settings} from './core/settings.ts';
import type {Catalog} from './lib/metrics.ts';
import {fromVitals, type VitalsSettings} from './lib/migrate.ts';
import {CARDS, type CardId, type SettingKey} from './lib/settingsSpec.ts';
import {MenuView, type MenuActions} from './menu/view.ts';
import {POINTS, type MenuLook} from './menu/section.ts';
import {Indicator} from './panel/indicator.ts';
import {ServiceClient, ServiceError, type Link} from './service/client.ts';

const MONITORS = ['net.nokyan.Resources', 'org.gnome.SystemMonitor', 'gnome-system-monitor', 'gnome-system-monitor_gnome-system-monitor',
    'io.missioncenter.MissionCenter', 'org.gnome.Usage', 'org.kde.plasma-systemmonitor', 'htop', 'btop'];

/** Everything between enable() and disable(). */
export class Runtime {
    private readonly extension: Extension;
    private readonly scope: Scope;
    private readonly settings: Settings;
    private readonly service: ServiceClient;
    private readonly indicator: Indicator;
    private readonly icons = new Map<string, Gio.Icon>();
    private readonly values = new Map<string, number>();
    private view: MenuView | null = null;
    private lastStep = 0;
    private planId = 0;

    constructor(extension: Extension, scope: Scope) {
        this.extension = extension;
        this.scope = scope;
        this.settings = new Settings(extension.getSettings());
        setDebugLogging(this.settings.get('debug-logging'));

        this.indicator = Indicator.create(scope, name => this.icon(name));
        this.service = new ServiceClient(scope, {
            catalog: catalog => this.catalogChanged(catalog),
            frame: (ids, values) => this.frame(ids, values),
            link: link => this.linkChanged(link),
        });
        scope.connect(this.indicator.popup, 'open-state-changed', (_m: unknown, open: boolean) => {
            if (open)
                this.openMenu();
        });
        scope.connect(this.indicator.popup, 'menu-closed', () => this.closeMenu());
        scope.add(() => this.closeMenu());
        this.place();
        this.fillPanel();

        // Not on screen (fullscreen window, hidden top bar, blank screen): nothing to measure for.
        scope.connect(this.indicator, 'notify::mapped', () => this.planSoon());
        const shield = Main.screenShield as unknown as {connect: never; disconnect: never} | null;
        if (shield)
            scope.connect(shield, 'active-changed', () => this.planSoon());
        this.settings.watch(scope, keys => this.settingsChanged(keys));
        this.planSoon();
    }

    private icon(name: string): Gio.Icon {
        let icon = this.icons.get(name);
        if (!icon) {
            icon = Gio.FileIcon.new(this.extension.dir.get_child('icons').get_child(`fathom-${name}-symbolic.svg`));
            this.icons.set(name, icon);
        }
        return icon;
    }

    // ----- what to measure ------------------------------------------------------

    private planSoon(): void {
        this.planId ||= this.scope.idle('plan', () => {
            this.planId = 0;
            this.plan();
        });
    }

    private plan(): void {
        const shield = Main.screenShield as unknown as {active: boolean} | null;
        const pinned = this.settings.get('pinned');
        const ids = [...new Set([...pinned, ...this.view?.ids() ?? []])];
        if (!this.indicator.mapped || shield?.active || !ids.length && !this.view) {
            this.service.want(null);
            return;
        }
        const seconds = this.settings.get(this.view ? 'menu-interval' : 'panel-interval');
        this.service.want({ids, intervalMs: seconds * 1000});
    }

    private readonly valueOf = (id: string): number => this.values.get(id) ?? NaN;

    private frame(ids: readonly string[], values: readonly number[]): void {
        ids.forEach((id, i) => this.values.set(id, values[i]));
        this.indicator.update(this.valueOf);
        if (this.view) {
            // A new subscription sends an extra frame: the graph must not run ahead of time.
            const now = Date.now();
            const step = now - this.lastStep > this.settings.get('menu-interval') * 700;
            if (step)
                this.lastStep = now;
            this.view.update(this.valueOf, step);
        }
    }

    private catalogChanged(catalog: Catalog): void {
        log.debug('catalog', catalog.generation, 'with', catalog.metrics.size, 'metrics');
        this.importVitals(catalog);
        for (const id of this.values.keys()) {
            if (!catalog.metrics.has(id))
                this.values.delete(id);
        }
        this.fillPanel();
        this.fillMenu();
        this.planSoon();
    }

    private linkChanged(link: Link): void {
        log.debug('service', link);
        this.indicator.setOffline(link === 'missing' || link === 'stalled');
        this.view?.setLink(link);
        if (link === 'missing' || link === 'stalled') {
            // Old numbers would look like current ones.
            this.values.clear();
            this.indicator.update(this.valueOf);
            this.view?.update(this.valueOf, false);
        }
    }

    /** Once, and only when the user has not chosen anything here yet. */
    private importVitals(catalog: Catalog): void {
        if (this.settings.get('vitals-imported'))
            return;
        this.settings.set('vitals-imported', true);
        if (this.settings.isChosen('pinned'))
            return;
        attempt('import from Vitals', () => {
            const source = this.extension.getSettings('org.gnome.shell.extensions.vitals');
            if (source.get_user_value('hot-sensors') === null)
                return;
            const vitals = Object.fromEntries(source.settings_schema.list_keys()
                .map(key => [key, source.get_value(key).deepUnpack()])) as unknown as VitalsSettings;
            const config = fromVitals(vitals, catalog);
            log.info('taking over the settings of Vitals:', JSON.stringify(config));
            this.settings.apply(config);
        });
    }

    // ----- top bar --------------------------------------------------------------

    private place(): void {
        this.indicator.place(this.extension.uuid, this.settings.get('panel-box'), this.settings.get('panel-index'));
    }

    private fillPanel(): void {
        this.indicator.fill(this.settings.get('pinned'), id => this.service.catalog?.metrics.get(id), {
            showIcons: this.settings.get('show-icons'), fixedWidth: this.settings.get('fixed-width'),
            highlight: this.settings.get('highlight'), format: this.settings.format(),
        });
        this.indicator.update(this.valueOf);
    }

    private settingsChanged(keys: ReadonlySet<SettingKey>): void {
        setDebugLogging(this.settings.get('debug-logging'));
        if (keys.has('panel-box') || keys.has('panel-index'))
            this.place();
        if (keys.has('vitals-imported') && this.service.catalog)
            this.importVitals(this.service.catalog);
        this.fillPanel();
        if (['cards', 'hide-inactive', 'highlight', 'extra-digit', 'temperature-unit', 'network-unit', 'size-unit']
            .some(key => keys.has(key as SettingKey)))
            this.fillMenu();
        this.planSoon();
    }

    // ----- menu -----------------------------------------------------------------

    private openMenu(): void {
        if (this.view)
            return;
        this.view = new MenuView(name => this.icon(name), {
            togglePin: id => {
                const pinned = this.settings.get('pinned');
                this.settings.set('pinned', pinned.includes(id) ? pinned.filter(p => p !== id) : [...pinned, id]);
            },
            isPinned: id => this.settings.get('pinned').includes(id),
            changed: () => this.plan(),
            settings: () => {
                this.close();
                this.extension.openPreferences();
            },
            monitor: this.monitor(),
        });
        this.indicator.holder.set_child(this.view.actor);
        this.view.setLink(this.service.link);
        this.fillMenu();
        this.plan();
        this.service.retry();
    }

    private fillMenu(): void {
        const {view} = this;
        const {catalog} = this.service;
        if (!view || !catalog)
            return;
        const look: MenuLook = {format: this.settings.format(), highlight: this.settings.get('highlight'),
            hideInactive: this.settings.get('hide-inactive')};
        const cards = this.settings.get('cards').filter((card): card is CardId => (CARDS as readonly string[]).includes(card));
        view.rebuild(cards, catalog, look);
        view.update(this.valueOf, false);
        this.service.history(view.graphIds(), this.settings.get('menu-interval') * 1000, POINTS).then(history => {
            if (this.view === view && !this.scope.destroyed) {
                view.setHistory(history);
                this.lastStep = Date.now();
            }
        }).catch((e: unknown) => {
            if (!(e instanceof ServiceError && e.reason === 'cancelled'))
                log.debug('no history:', e);
        });
    }

    private closeMenu(): void {
        const {view} = this;
        if (!view)
            return;
        this.view = null;
        view.actor.destroy();
        if (!this.scope.destroyed)
            this.plan();
    }

    private close(): void {
        this.indicator.popup.close(BoxPointer.PopupAnimation.FULL);
    }

    private monitor(): MenuActions['monitor'] {
        const apps = Shell.AppSystem.get_default();
        const wanted = this.settings.get('monitor-app').trim();
        const candidates = wanted ? [wanted] : MONITORS;
        for (const id of candidates) {
            const app = apps.lookup_app(id.endsWith('.desktop') ? id : `${id}.desktop`);
            if (app) {
                return {name: app.get_name(), open: () => {
                    this.close();
                    app.activate();
                }};
            }
        }
        if (!wanted)
            return null;
        return {name: wanted.split(/\s+/)[0].split('/').pop()!, open: () => {
            this.close();
            try {
                Gio.AppInfo.create_from_commandline(wanted, null, Gio.AppInfoCreateFlags.NONE)
                    .launch([], global.create_app_launch_context(0, -1));
            } catch (e) {
                reportError('monitor', e);
                Main.notifyError('Fathom', (e as Error).message);
            }
        }};
    }
}
