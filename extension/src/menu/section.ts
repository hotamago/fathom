import Clutter from 'gi://Clutter';
import Pango from 'gi://Pango';
import St from 'gi://St';

import {gettext as _} from 'resource:///org/gnome/shell/extensions/extension.js';

import {ease} from '../core/ease.ts';
import {formatText, type FormatOptions} from '../lib/format.ts';
import {floorOf, Series} from '../lib/graph.ts';
import {BATTERY_STATES, translate} from '../lib/labels.ts';
import {isInactive, levelOf, type Catalog, type Metric, type Section, type Values} from '../lib/metrics.ts';
import {LEVELS, type Icons} from '../panel/indicator.ts';
import {Bars, Graph} from './graph.ts';

export interface MenuLook {
    format: FormatOptions;
    highlight: boolean;
    hideInactive: boolean;
}
export interface SectionActions {
    toggle(key: string): void;
    togglePin(id: string): void;
    isPinned(id: string): boolean;
}

export const POINTS = 60;
export const tr = (text: string) => translate(text, _);

export function valueText(metric: Metric | undefined, value: number, format: FormatOptions): string {
    if (metric?.kind === 'battery-state')
        return tr(BATTERY_STATES[value] ?? '') || '–';
    return formatText(metric?.kind ?? '', value, format);
}

/** Sets text and level only when they change: every write lays the menu out again. */
class ValueLabel {
    readonly actor: St.Label;
    private level = 0;

    constructor(styleClass: string) {
        this.actor = new St.Label({style_class: `fathom-value ${styleClass}`, y_align: Clutter.ActorAlign.CENTER});
        this.actor.clutter_text.ellipsize = Pango.EllipsizeMode.NONE;
    }

    set(text: string, level: 0 | 1 | 2 = 0): void {
        if (this.actor.text !== text)
            this.actor.text = text;
        if (level !== this.level) {
            if (this.level)
                this.actor.remove_style_class_name(LEVELS[this.level]);
            if (level)
                this.actor.add_style_class_name(LEVELS[level]);
            this.level = level;
        }
    }
}

/** A metric of an unfolded section. A click pins it to the top bar. */
class Row {
    readonly actor: St.Button;
    private readonly value = new ValueLabel('fathom-row-value');
    private readonly extra: ValueLabel | null;
    private readonly extraMetric: Metric | undefined;
    private readonly pin: St.Icon;
    private pinned = false;

    readonly metric: Metric;

    /** `extra`: a second value of the same thing, which the click does not pin. */
    constructor(metric: Metric, icons: Icons, actions: SectionActions, extra?: Metric) {
        this.metric = metric;
        this.extraMetric = extra;
        this.extra = extra ? new ValueLabel('fathom-extra') : null;
        const box = new St.BoxLayout({x_expand: true});
        const name = new St.Label({text: tr(metric.label), x_expand: true, y_align: Clutter.ActorAlign.CENTER});
        this.pin = new St.Icon({style_class: 'fathom-pin', gicon: icons('pin')});
        box.add_child(name);
        if (this.extra)
            box.add_child(this.extra.actor);
        box.add_child(this.value.actor);
        box.add_child(this.pin);
        this.actor = new St.Button({style_class: 'popup-menu-item fathom-row', child: box, x_expand: true, can_focus: true,
            track_hover: true, accessible_name: tr(metric.label)});
        this.actor.connect('clicked', () => {
            actions.togglePin(metric.id);
            this.showPin(actions.isPinned(metric.id));
        });
        for (const signal of ['notify::hover', 'key-focus-in', 'key-focus-out'])
            this.actor.connect(signal, () => this.showPin(this.pinned));
        this.showPin(actions.isPinned(metric.id));
    }

    showPin(pinned: boolean): void {
        this.pinned = pinned;
        this.pin.opacity = pinned ? 255 : this.actor.hover || this.actor.has_key_focus() ? 110 : 0;
    }

    get ids(): string[] {
        return this.extraMetric ? [this.metric.id, this.extraMetric.id] : [this.metric.id];
    }

    update(values: Values, look: MenuLook): void {
        const value = values(this.metric.id);
        if (this.extraMetric)
            this.extra?.set(valueText(this.extraMetric, values(this.extraMetric.id), look.format));
        this.value.set(valueText(this.metric, value, look.format), look.highlight ? levelOf(this.metric, value) : 0);
        const hidden = look.hideInactive && isInactive(this.metric, value);
        if (this.actor.visible === hidden)
            this.actor.visible = !hidden;
    }
}

/** One entry of the menu: headline with a small graph, unfolds into rows. */
export class SectionView {
    readonly actor = new St.BoxLayout({style_class: 'fathom-section', orientation: Clutter.Orientation.VERTICAL, x_expand: true});
    readonly section: Section;
    private readonly catalog: Catalog;
    private readonly look: MenuLook;
    private readonly icons: Icons;
    private readonly actions: SectionActions;
    private readonly note = new St.Label({style_class: 'fathom-note'});
    private readonly value = new ValueLabel('fathom-headline');
    private readonly second = new ValueLabel('fathom-second');
    private readonly arrow = new St.Icon({style_class: 'fathom-arrow', icon_name: 'pan-end-symbolic'});
    private readonly series: Series[];
    private readonly graph: Graph;
    private details: {box: St.BoxLayout; rows: Row[]; bars: Bars | null; graph: Graph; top: St.Label} | null = null;

    constructor(section: Section, catalog: Catalog, look: MenuLook, icons: Icons, actions: SectionActions) {
        this.section = section;
        this.catalog = catalog;
        this.look = look;
        this.icons = icons;
        this.actions = actions;
        this.series = section.graph.map(() => new Series(POINTS));

        const title = new St.Label({style_class: 'fathom-title', text: tr(section.title)});
        const names = new St.BoxLayout({style_class: 'fathom-names', orientation: Clutter.Orientation.VERTICAL,
            y_align: Clutter.ActorAlign.CENTER});
        names.add_child(title);
        names.add_child(this.note);
        const values = new St.BoxLayout({style_class: 'fathom-values', orientation: Clutter.Orientation.VERTICAL,
            y_align: Clutter.ActorAlign.CENTER});
        this.value.actor.x_align = Clutter.ActorAlign.END;
        this.second.actor.x_align = Clutter.ActorAlign.END;
        values.add_child(this.value.actor);
        values.add_child(this.second.actor);
        this.graph = this.makeGraph('fathom-spark');
        this.graph.y_align = Clutter.ActorAlign.CENTER;

        const head = new St.BoxLayout({x_expand: true});
        head.add_child(new St.Icon({style_class: 'fathom-section-icon', gicon: icons(section.icon)}));
        head.add_child(names);
        head.add_child(this.graph);
        head.add_child(values);
        head.add_child(this.arrow);
        const button = new St.Button({style_class: 'popup-menu-item fathom-head', child: head, x_expand: true,
            can_focus: true, accessible_name: tr(section.title)});
        button.connect('clicked', () => actions.toggle(section.key));
        this.actor.add_child(button);
    }

    private makeGraph(styleClass: string): Graph {
        const kind = this.catalog.metrics.get(this.section.graph[0])?.kind ?? '';
        return Graph.create(styleClass, this.series, this.section.top, floorOf(kind));
    }

    get expanded(): boolean {
        return this.details !== null;
    }

    /** What {@link update} needs to be asked for. */
    get detailIds(): string[] {
        return this.details?.rows.flatMap(row => row.ids) ?? [];
    }

    setHistory(history: Record<string, number[]>): void {
        this.section.graph.forEach((id, i) => {
            const points = history[id];
            if (points)
                this.series[i] = new Series(POINTS, points);
        });
        this.graph.replace(this.series);
        this.details?.graph.replace(this.series);
    }

    expand(animate: boolean): void {
        if (this.details)
            return;
        const {section} = this;
        const box = new St.BoxLayout({style_class: 'fathom-details', orientation: Clutter.Orientation.VERTICAL, x_expand: true});
        const graph = this.makeGraph('fathom-large');
        const top = new St.Label({style_class: 'fathom-top'});
        box.add_child(top);
        box.add_child(graph);
        const bars = section.cores.length ? Bars.create() : null;
        if (bars)
            box.add_child(bars);
        const rows: Row[] = [];
        // One device needs no heading: the section is about it.
        const several = new Set(section.details.map(m => m.device)).size > 1;
        let device = '';
        for (const metric of section.details) {
            if (several && metric.device !== device) {
                device = metric.device;
                box.add_child(new St.Label({style_class: 'fathom-device', text: tr(device)}));
            }
            const row = new Row(metric, this.icons, this.actions);
            rows.push(row);
            box.add_child(row.actor);
        }
        for (let i = 0; i < section.cores.length; i += 2) {
            const pair = new St.BoxLayout({style_class: 'fathom-pair', x_expand: true});
            (pair.layout_manager as Clutter.BoxLayout).homogeneous = true;
            for (const {usage, frequency} of section.cores.slice(i, i + 2)) {
                const row = new Row(usage, this.icons, this.actions, frequency);
                rows.push(row);
                pair.add_child(row.actor);
            }
            box.add_child(pair);
        }
        this.details = {box, rows, bars, graph, top};
        this.actor.add_child(box);
        this.actor.add_style_class_name('fathom-open');
        this.arrow.icon_name = 'pan-down-symbolic';
        if (animate) {
            box.opacity = 0;
            ease(box, {opacity: 255, duration: 180, mode: Clutter.AnimationMode.EASE_OUT_QUAD});
        }
    }

    collapse(): void {
        this.details?.box.destroy();
        this.details = null;
        this.actor.remove_style_class_name('fathom-open');
        this.arrow.icon_name = 'pan-end-symbolic';
    }

    /** `step`: the graph moves on by one point. */
    update(value: Values, step: boolean): void {
        const {section, look, catalog} = this;
        const metric = (id: string) => catalog.metrics.get(id);
        const level = (id: string) => look.highlight ? levelOf(metric(id)!, value(id)) : 0;
        const text = (id: string) => valueText(metric(id), value(id), look.format);

        this.value.set(tr(section.prefixes[0]) + text(section.value), level(section.value));
        const second = section.second.find(id => value(id) > 0) ?? section.second[0];
        this.second.actor.visible = second !== undefined;
        if (second)
            this.second.set(tr(section.prefixes[1]) + text(second), level(second));
        const {template, ids} = section.note(value);
        const rest = [...ids];
        const note = tr(template).replaceAll('%s', () => text(rest.shift()!));
        if (this.note.text !== note)
            this.note.text = note;
        this.note.visible = note !== '';

        if (step) {
            section.graph.forEach((id, i) => this.series[i].push(value(id)));
            this.graph.refresh();
        }
        if (this.details) {
            const {rows, bars, graph, top} = this.details;
            for (const row of rows)
                row.update(value, look);
            bars?.setValues(section.cores.map(core => value(core.usage.id)));
            if (step)
                graph.refresh();
            const limit = formatText(metric(section.graph[0])?.kind ?? '', graph.top, look.format);
            if (top.text !== limit)
                top.text = limit;
        }
    }
}
