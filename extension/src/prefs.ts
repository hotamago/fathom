/**
 * Preferences window (runs in its own GTK4/libadwaita process, not in gnome-shell).
 */

import Adw from 'gi://Adw';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Gtk from 'gi://Gtk';

import {
    ExtensionPreferences, gettext as _,
} from 'resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js';

import {Settings} from './core/settings.ts';
import {translate} from './lib/labels.ts';
import {Catalog, search, type Metric, type MetricRow} from './lib/metrics.ts';
import {CARDS, SETTINGS, type CardId, type SettingKey} from './lib/settingsSpec.ts';

const SERVICE_NAME = 'io.github.hotamago.Fathom';
const SERVICE_PATH = '/io/github/hotamago/Fathom';
const SERVICE_IFACE = 'io.github.hotamago.Fathom1';
const HOMEPAGE = 'https://github.com/hotamago/fathom';
const CALL_TIMEOUT = 8000;
const MAX_RESULTS = 200;

Gio._promisify(Gio.DBusConnection.prototype, 'call', 'call_finish');

type Choice = readonly [value: string, label: string];

/** "Usage" alone could be the processor or the memory. */
function metricTitle(metric: Metric): string {
    const label = translate(metric.label, _);
    const groups: Record<string, string> = {cpu: _('Processor'), memory: _('Memory'), storage: _('Storage')};
    const device = translate(metric.device, _) || (groups[metric.group] ?? '');
    return device ? `${device}: ${label}` : label;
}

function isNotInstalled(error: unknown): boolean {
    const e = error as GLib.Error;
    const is = (code: number) => e.matches?.(Gio.dbus_error_quark(), code) ?? false;
    return is(Gio.DBusError.SERVICE_UNKNOWN) || is(Gio.DBusError.SPAWN_EXEC_FAILED)
        || is(Gio.DBusError.SPAWN_CHILD_EXITED) || is(Gio.DBusError.SPAWN_SERVICE_NOT_FOUND);
}

export default class FathomPreferences extends ExtensionPreferences {
    private window!: Adw.PreferencesWindow;
    private settings!: Gio.Settings;
    private store!: Settings;
    private catalog: Catalog | null = null;
    private serviceRow: Adw.ActionRow | null = null;
    private pinnedGroup!: Adw.PreferencesGroup;
    private cardsGroup!: Adw.PreferencesGroup;
    private pinnedRows: Gtk.Widget[] = [];
    private cardRows: Gtk.Widget[] = [];
    private cleanups: (() => void)[] = [];
    private closed = false;

    override async fillPreferencesWindow(window: Adw.PreferencesWindow): Promise<void> {
        this.window = window;
        this.settings = this.getSettings();
        this.store = new Settings(this.settings);
        this.catalog = null;
        this.serviceRow = null;
        this.pinnedRows = [];
        this.cardRows = [];
        this.cleanups = [];
        this.closed = false;

        window.set_default_size(640, 800);
        window.set_search_enabled(true);
        window.add(this.topBarPage());
        window.add(this.menuPage());
        window.add(this.unitsPage());
        window.add(this.aboutPage());

        this.watch('pinned', () => this.syncPinned());
        this.watch('cards', () => this.syncCards());
        window.connect('close-request', () => {
            this.closed = true;
            for (const disconnect of this.cleanups)
                disconnect();
            this.cleanups = [];
            return false;
        });

        void this.loadCatalog();
        void this.loadServiceState();
    }

    // ----- pages ----------------------------------------------------------------

    private topBarPage(): Adw.PreferencesPage {
        const page = new Adw.PreferencesPage({title: _('Top bar'), icon_name: 'view-continuous-symbolic'});

        this.pinnedGroup = new Adw.PreferencesGroup({title: _('Shown metrics')});
        const add = new Gtk.Button({label: _('Add…'), valign: Gtk.Align.CENTER});
        add.connect('clicked', () => this.openAddDialog());
        this.pinnedGroup.set_header_suffix(add);
        this.syncPinned();
        page.add(this.pinnedGroup);

        const place = new Adw.PreferencesGroup({title: _('Place')});
        place.add(this.comboRow('panel-box', _('Part of the top bar'), [
            ['left', _('Left')], ['center', _('Center')], ['right', _('Right')],
        ]));
        place.add(this.spinRow('panel-index', _('Place inside that part'), _('0 = first, -1 = last')));
        page.add(place);

        const look = new Adw.PreferencesGroup({title: _('Look')});
        look.add(this.switchRow('show-icons', _('Show icons'), _('An icon next to each value in the top bar')));
        look.add(this.switchRow('fixed-width', _('Fixed width'),
            _('Reserve room for the widest value so the top bar does not move')));
        look.add(this.switchRow('highlight', _('Highlight warnings'),
            _('Color values that reach their warning or critical limit')));
        look.add(this.spinRow('panel-interval', _('Update interval'), _('Seconds between updates of the top bar')));
        page.add(look);

        return page;
    }

    private menuPage(): Adw.PreferencesPage {
        const page = new Adw.PreferencesPage({title: _('Menu'), icon_name: 'view-list-symbolic'});

        this.cardsGroup = new Adw.PreferencesGroup({title: _('Cards')});
        this.syncCards();
        page.add(this.cardsGroup);

        const behavior = new Adw.PreferencesGroup({title: _('Behavior')});
        behavior.add(this.spinRow('menu-interval', _('Update interval'), _('Seconds between updates while the menu is open')));
        behavior.add(this.switchRow('hide-inactive', _('Hide inactive sensors'),
            _('Leave out fans and inputs that report nothing')));
        behavior.add(this.entryRow('monitor-app', _('System monitor'),
            _('Desktop file id or command, empty to find one automatically')));
        page.add(behavior);

        return page;
    }

    private unitsPage(): Adw.PreferencesPage {
        const page = new Adw.PreferencesPage({
            title: _('Units'),
            icon_name: 'preferences-desktop-locale-symbolic',
        });
        const group = new Adw.PreferencesGroup();
        group.add(this.comboRow('temperature-unit', _('Temperature'), [
            ['celsius', _('Celsius (°C)')], ['fahrenheit', _('Fahrenheit (°F)')],
        ]));
        group.add(this.comboRow('network-unit', _('Network traffic'), [
            ['bytes', _('Bytes')], ['bits', _('Bits')],
        ]));
        group.add(this.comboRow('size-unit', _('Sizes'), [
            ['binary', _('GiB (1024)')], ['decimal', _('GB (1000)')],
        ]));
        group.add(this.switchRow('extra-digit', _('Extra digit'), _('One more digit after the decimal point')));
        page.add(group);
        return page;
    }

    private aboutPage(): Adw.PreferencesPage {
        const page = new Adw.PreferencesPage({title: _('About'), icon_name: 'help-about-symbolic'});
        const group = new Adw.PreferencesGroup();

        const service = new Adw.ActionRow({title: _('Service'), subtitle: _('Checking…')});
        this.serviceRow = service;
        group.add(service);

        const vitals = new Adw.ActionRow({
            title: _('Vitals settings'),
            subtitle: _('Take the settings of the Vitals extension over again'),
        });
        const takeOver = new Gtk.Button({label: _('Take over settings of Vitals again'), valign: Gtk.Align.CENTER});
        takeOver.connect('clicked', () => {
            // In this order: the extension keeps what the user pinned.
            this.settings.reset('pinned');
            this.settings.set_boolean('vitals-imported', false);
        });
        vitals.add_suffix(takeOver);
        group.add(vitals);

        const link = new Adw.ActionRow({title: 'Fathom', subtitle: HOMEPAGE, activatable: true});
        link.add_suffix(new Gtk.Image({icon_name: 'adw-external-link-symbolic'}));
        link.connect('activated', () => {
            new Gtk.UriLauncher({uri: HOMEPAGE}).launch(this.window, null, null);
        });
        group.add(link);

        group.add(this.switchRow('debug-logging', _('Debug logging'), _('Verbose logging to the journal')));
        page.add(group);
        return page;
    }

    // ----- lists that settings can change ---------------------------------------

    private syncPinned(): void {
        for (const row of this.pinnedRows)
            this.pinnedGroup.remove(row);
        this.pinnedRows = [];

        const ids = this.store.get('pinned');
        ids.forEach((id, index) => {
            const metric = this.catalog?.metrics.get(id);
            const row = new Adw.ActionRow({
                use_markup: false,
                title: metric ? metricTitle(metric) : id,
                subtitle: metric ? id : this.catalog ? _('Not on this machine at the moment') : '',
            });
            row.add_suffix(this.iconButton('go-up-symbolic', _('Move up'), index > 0, () => this.movePinned(id, -1)));
            row.add_suffix(this.iconButton('go-down-symbolic', _('Move down'), index < ids.length - 1,
                () => this.movePinned(id, 1)));
            row.add_suffix(this.iconButton('user-trash-symbolic', _('Remove'), true, () => this.removePinned(id)));
            this.pinnedGroup.add(row);
            this.pinnedRows.push(row);
        });
    }

    private syncCards(): void {
        for (const row of this.cardRows)
            this.cardsGroup.remove(row);
        this.cardRows = [];

        const shown = this.shownCards();
        const cards = [...shown, ...CARDS.filter(card => !shown.includes(card))];
        for (const card of cards) {
            const index = shown.indexOf(card);
            const row = new Adw.ActionRow({title: this.cardTitle(card)});
            row.add_suffix(this.iconButton('go-up-symbolic', _('Move up'), index > 0, () => this.moveCard(card, -1)));
            row.add_suffix(this.iconButton('go-down-symbolic', _('Move down'), index >= 0 && index < shown.length - 1,
                () => this.moveCard(card, 1)));
            const toggle = new Gtk.Switch({active: index >= 0, valign: Gtk.Align.CENTER});
            toggle.connect('notify::active', () => this.setCardShown(card, toggle.get_active()));
            row.add_suffix(toggle);
            this.cardsGroup.add(row);
            this.cardRows.push(row);
        }
    }

    private shownCards(): CardId[] {
        const isCard = (id: string): id is CardId => (CARDS as readonly string[]).includes(id);
        return [...new Set(this.store.get('cards').filter(isCard))];
    }

    private cardTitle(card: CardId): string {
        const titles: Record<CardId, string> = {
            cpu: _('Processor'),
            memory: _('Memory'),
            gpu: _('Graphics'),
            network: _('Network'),
            storage: _('Storage'),
            sensors: _('Sensors'),
            battery: _('Battery'),
            system: _('System'),
        };
        return titles[card];
    }

    private movePinned(id: string, step: -1 | 1): void {
        const pinned = this.store.get('pinned');
        const index = pinned.indexOf(id);
        const target = index + step;
        if (index < 0 || target < 0 || target >= pinned.length)
            return;
        [pinned[index], pinned[target]] = [pinned[target], pinned[index]];
        this.store.set('pinned', pinned);
        // The rows were just made anew: keep the keyboard where it was.
        this.pinnedRows[target]?.grab_focus();
    }

    private removePinned(id: string): void {
        this.store.set('pinned', this.store.get('pinned').filter(other => other !== id));
    }

    private addPinned(id: string): void {
        const pinned = this.store.get('pinned');
        if (!pinned.includes(id))
            this.store.set('pinned', [...pinned, id]);
    }

    private moveCard(card: CardId, step: -1 | 1): void {
        const cards = this.shownCards();
        const index = cards.indexOf(card);
        const target = index + step;
        if (index < 0 || target < 0 || target >= cards.length)
            return;
        [cards[index], cards[target]] = [cards[target], cards[index]];
        this.store.set('cards', cards);
        this.cardRows[target]?.grab_focus();
    }

    private setCardShown(card: CardId, shown: boolean): void {
        const cards = this.shownCards();
        if (shown === cards.includes(card))
            return;
        this.store.set('cards', shown ? [...cards, card] : cards.filter(other => other !== card));
    }

    // ----- row helpers ----------------------------------------------------------

    private switchRow(key: SettingKey, title: string, subtitle: string): Adw.SwitchRow {
        const row = new Adw.SwitchRow({title, subtitle});
        this.settings.bind(key, row, 'active', Gio.SettingsBindFlags.DEFAULT);
        return row;
    }

    private spinRow(key: SettingKey, title: string, subtitle: string): Adw.SpinRow {
        const spec = SETTINGS[key];
        if (spec.type !== 'i')
            throw new Error(`${key} is not an integer`);
        const adjustment = new Gtk.Adjustment({
            lower: spec.min, upper: spec.max, step_increment: 1, page_increment: 10,
        });
        const row = new Adw.SpinRow({title, subtitle, adjustment, digits: 0});
        this.settings.bind(key, adjustment, 'value', Gio.SettingsBindFlags.DEFAULT);
        return row;
    }

    private comboRow(key: SettingKey, title: string, choices: readonly Choice[]): Adw.ComboRow {
        const model = new Gtk.StringList();
        for (const choice of choices)
            model.append(choice[1]);
        const row = new Adw.ComboRow({title, model});
        const sync = () => {
            const index = choices.findIndex(choice => choice[0] === this.settings.get_string(key));
            row.set_selected(Math.max(0, index));
        };
        sync();
        this.watch(key, sync);
        row.connect('notify::selected', () => {
            const choice = choices[row.get_selected()];
            if (choice && this.settings.get_string(key) !== choice[0])
                this.settings.set_string(key, choice[0]);
        });
        return row;
    }

    private entryRow(key: SettingKey, title: string, hint: string): Adw.EntryRow {
        const row = new Adw.EntryRow({title, tooltip_text: hint, show_apply_button: true, text: this.settings.get_string(key)});
        row.connect('apply', () => this.settings.set_string(key, row.get_text()));
        this.watch(key, () => {
            const text = this.settings.get_string(key);
            if (row.get_text() !== text)
                row.set_text(text);
        });
        return row;
    }

    private iconButton(icon: string, tooltip: string, sensitive: boolean, clicked: () => void): Gtk.Button {
        const button = new Gtk.Button({
            icon_name: icon, tooltip_text: tooltip, valign: Gtk.Align.CENTER, css_classes: ['flat'], sensitive,
        });
        button.connect('clicked', clicked);
        return button;
    }

    private watch(key: SettingKey, callback: () => void): void {
        const id = this.settings.connect(`changed::${key}`, callback);
        this.cleanups.push(() => this.settings.disconnect(id));
    }

    // ----- add dialog -----------------------------------------------------------

    private openAddDialog(): void {
        const dialog = new Adw.Dialog({title: _('Add metric'), content_width: 460, content_height: 520});
        const toolbar = new Adw.ToolbarView();
        toolbar.add_top_bar(new Adw.HeaderBar());
        dialog.set_child(toolbar);

        const {catalog} = this;
        if (!catalog) {
            const message = new Gtk.Label({
                label: _('The service is not running.'),
                wrap: true, hexpand: true, vexpand: true,
                valign: Gtk.Align.CENTER, justify: Gtk.Justification.CENTER,
                css_classes: ['dim-label'],
            });
            toolbar.set_content(message);
            dialog.present(this.window);
            return;
        }

        const pinned = new Set(this.store.get('pinned'));
        const found = new Map<Adw.ActionRow, Metric>();
        const box = new Gtk.Box({
            orientation: Gtk.Orientation.VERTICAL, spacing: 12,
            margin_top: 12, margin_bottom: 12, margin_start: 12, margin_end: 12,
        });
        const entry = new Gtk.SearchEntry({placeholder_text: _('Search metrics')});
        const list = new Gtk.ListBox({
            activate_on_single_click: true,
            selection_mode: Gtk.SelectionMode.NONE,
            css_classes: ['boxed-list'],
        });
        const empty = new Gtk.Label({label: _('No metric matches.'), css_classes: ['dim-label']});
        empty.set_visible(false);
        const scrolled = new Gtk.ScrolledWindow({
            hscrollbar_policy: Gtk.PolicyType.NEVER,
            vscrollbar_policy: Gtk.PolicyType.AUTOMATIC,
            vexpand: true,
        });
        scrolled.set_child(list);

        const fill = () => {
            list.remove_all();
            found.clear();
            const candidates = search(catalog.metrics.values(), entry.get_text())
                .filter(metric => !pinned.has(metric.id)).slice(0, MAX_RESULTS);
            for (const metric of candidates) {
                const row = new Adw.ActionRow({use_markup: false, title: metricTitle(metric), subtitle: metric.id});
                row.add_suffix(new Gtk.Image({icon_name: 'list-add-symbolic'}));
                found.set(row, metric);
                list.append(row);
            }
            empty.set_visible(candidates.length === 0);
        };

        entry.connect('search-changed', fill);
        list.connect('row-activated', (_list, row) => {
            const metric = found.get(row as Adw.ActionRow);
            if (!metric)
                return;
            this.addPinned(metric.id);
            dialog.close();
        });

        box.append(entry);
        box.append(scrolled);
        box.append(empty);
        toolbar.set_content(box);
        fill();
        dialog.present(this.window);
        entry.grab_focus();
    }

    // ----- service --------------------------------------------------------------

    private async loadCatalog(): Promise<void> {
        try {
            const reply = await Gio.DBus.session.call(SERVICE_NAME, SERVICE_PATH, SERVICE_IFACE, 'GetCatalog', null,
                new GLib.VariantType('(ua(ssssssddd)a{ss})'), Gio.DBusCallFlags.NONE, CALL_TIMEOUT, null);
            const [generation, rows, info] = reply.deepUnpack<[number, MetricRow[], Record<string, string>]>();
            this.catalog = new Catalog(generation, rows, info);
        } catch {
            this.catalog = null;
        }
        if (!this.closed)
            this.syncPinned();
    }

    private async loadServiceState(): Promise<void> {
        try {
            const reply = await Gio.DBus.session.call(SERVICE_NAME, SERVICE_PATH,
                'org.freedesktop.DBus.Properties', 'Get', new GLib.Variant('(ss)', [SERVICE_IFACE, 'Version']),
                new GLib.VariantType('(v)'), Gio.DBusCallFlags.NONE, CALL_TIMEOUT, null);
            const version = reply.get_child_value(0).get_variant().get_string()[0];
            if (!this.closed && this.serviceRow)
                this.serviceRow.subtitle = _('Version %s').replace('%s', version);
        } catch (e) {
            if (!this.closed && this.serviceRow)
                this.serviceRow.subtitle = isNotInstalled(e) ? _('Not installed') : _('Does not answer');
        }
    }
}
