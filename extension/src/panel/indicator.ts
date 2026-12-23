import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GObject from 'gi://GObject';
import Pango from 'gi://Pango';
import St from 'gi://St';

import * as BoxPointer from 'resource:///org/gnome/shell/ui/boxpointer.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';
import type * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';

import {quietly} from '../core/guard.ts';
import type {Scope} from '../core/scope.ts';
import {formatText, UNKNOWN, widestTexts, type FormatOptions} from '../lib/format.ts';
import {iconOf, levelOf, type Metric} from '../lib/metrics.ts';
import type {Config} from '../lib/settingsSpec.ts';

export type Icons = (name: string) => Gio.Icon;
export const LEVELS = ['', 'fathom-warning', 'fathom-critical'] as const;

export interface PanelLook {
    showIcons: boolean;
    fixedWidth: boolean;
    highlight: boolean;
    format: FormatOptions;
}

/** One pinned metric in the top bar. */
class Chip {
    readonly actor = new St.BoxLayout({style_class: 'fathom-chip', y_align: Clutter.ActorAlign.CENTER});
    readonly id: string;
    private readonly metric: Metric | undefined;
    private readonly look: PanelLook;
    private readonly label = new St.Label({style_class: 'fathom-chip-value', text: UNKNOWN, y_align: Clutter.ActorAlign.CENTER});
    private level = 0;
    private room = 0;

    constructor(id: string, metric: Metric | undefined, look: PanelLook, icons: Icons) {
        this.id = id;
        this.metric = metric;
        this.look = look;
        if (look.showIcons)
            this.actor.add_child(new St.Icon({style_class: 'fathom-chip-icon', gicon: icons(iconOf(id, metric))}));
        this.actor.add_child(this.label);
        this.label.clutter_text.ellipsize = Pango.EllipsizeMode.NONE;
        if (look.fixedWidth && metric)
            this.label.connect('style-changed', () => this.reserve(metric));
    }

    /** Room for the widest text, measured with the font the theme gives. */
    private reserve(metric: Metric): void {
        const layout = this.label.clutter_text.get_layout().copy();
        const widths = widestTexts(metric.kind, this.look.format).map(text => {
            layout.set_text(text, -1);
            return layout.get_pixel_size()[0];
        });
        const {scaleFactor} = St.ThemeContext.get_for_stage(global.stage);
        const room = Math.ceil(Math.max(...widths) / scaleFactor);
        if (room !== this.room) {
            this.room = room;
            this.label.set_style(`width: ${room}px;`);
        }
    }

    update(value: number): void {
        const text = this.metric ? formatText(this.metric.kind, value, this.look.format) : UNKNOWN;
        // Setting the same text again would still lay out and draw the whole top bar.
        if (text !== this.label.text)
            this.label.text = text;
        const level = this.metric && this.look.highlight ? levelOf(this.metric, value) : 0;
        if (level !== this.level) {
            if (this.level)
                this.label.remove_style_class_name(LEVELS[this.level]);
            if (level)
                this.label.add_style_class_name(LEVELS[level]);
            this.level = level;
        }
    }
}

/** The button in the top bar with the pinned metrics, and the menu below it. */
export class Indicator extends PanelMenu.Button {
    static {
        GObject.registerClass({GTypeName: 'FathomIndicator'}, this);
    }

    private row!: St.BoxLayout;
    /** Always there: a menu without children does not open. */
    holder!: St.Bin;
    private chips: Chip[] = [];
    private icons!: Icons;
    private gone = false;

    static create(scope: Scope, icons: Icons): Indicator {
        const indicator = new Indicator(0.5, 'Fathom', false);
        indicator.icons = icons;
        indicator.add_style_class_name('fathom-indicator');
        indicator.row = new St.BoxLayout({style_class: 'fathom-chips', y_align: Clutter.ActorAlign.CENTER});
        indicator.add_child(indicator.row);
        indicator.holder = new St.Bin({x_expand: true, y_expand: true});
        indicator.popup.box.add_child(indicator.holder);
        indicator.popup.actor.add_style_class_name('fathom-menu');
        // The shell destroys the whole stage when it quits, without switching extensions off first.
        scope.connect(indicator, 'destroy', () => {
            indicator.gone = true;
            indicator.chips = [];
        });
        scope.add(() => indicator.release());
        return indicator;
    }

    get popup(): PopupMenu.PopupMenu {
        return this.menu as PopupMenu.PopupMenu;
    }

    /** Put it where the settings say, also when it is somewhere else already. */
    place(role: string, box: Config['panel-box'], index: number): void {
        const {panel} = Main;
        if (!(role in panel.statusArea)) {
            panel.addToStatusArea(role, this, index, box);
            return;
        }
        const boxes = panel as unknown as Record<string, Clutter.Actor>;
        this.container.get_parent()?.remove_child(this.container);
        boxes[`_${box}Box`].insert_child_at_index(this.container, Math.min(index, boxes[`_${box}Box`].get_n_children()));
    }

    fill(ids: readonly string[], metricOf: (id: string) => Metric | undefined, look: PanelLook): void {
        if (this.gone)
            return;
        this.row.destroy_all_children();
        this.chips = ids.map(id => new Chip(id, metricOf(id), look, this.icons));
        for (const chip of this.chips)
            this.row.add_child(chip.actor);
        if (!ids.length)
            this.row.add_child(new St.Icon({style_class: 'system-status-icon', gicon: this.icons('logo')}));
    }

    update(value: (id: string) => number): void {
        for (const chip of this.chips)
            chip.update(value(chip.id));
    }

    setOffline(offline: boolean): void {
        if (!this.gone)
            this.row.opacity = offline ? 140 : 255;
    }

    private release(): void {
        if (this.gone)
            return;
        const menu = this.popup;
        quietly(() => menu.close(BoxPointer.PopupAnimation.NONE));
        // The panel connects to the menu with connectObject(). A menu is not a GObject, so nothing ever undoes that
        // and every disable() (each screen lock) would keep the whole menu alive.
        (menu as unknown as {disconnectObject(o: unknown): void}).disconnectObject(Main.panel);
        this.chips = [];
        this.destroy();
    }
}
