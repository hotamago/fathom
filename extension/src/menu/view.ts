import Clutter from 'gi://Clutter';
import St from 'gi://St';

import {gettext as _} from 'resource:///org/gnome/shell/extensions/extension.js';

import {headlineIds, sections, type Catalog, type Values} from '../lib/metrics.ts';
import type {CardId} from '../lib/settingsSpec.ts';
import type {Icons} from '../panel/indicator.ts';
import type {Link} from '../service/client.ts';
import {SectionView, type MenuLook, type SectionActions} from './section.ts';

export interface MenuActions {
    togglePin(id: string): void;
    isPinned(id: string): boolean;
    /** Another set of metrics is needed. */
    changed(): void;
    settings(): void;
    /** Name and starter of the installed system monitor, if there is one. */
    monitor: {name: string; open(): void} | null;
}

/** What the menu shows while it is open. Built on opening and destroyed on closing. */
export class MenuView {
    readonly actor = new St.BoxLayout({style_class: 'fathom-view', orientation: Clutter.Orientation.VERTICAL, x_expand: true});
    private readonly icons: Icons;
    private readonly actions: MenuActions;
    private readonly list = new St.BoxLayout({style_class: 'fathom-list', orientation: Clutter.Orientation.VERTICAL, x_expand: true});
    private readonly scroll: St.ScrollView;
    private readonly notice = new St.Label({style_class: 'fathom-notice', visible: false});
    private views: SectionView[] = [];
    private open: string | null = null;
    /** Just unfolded: bring it into view once its size is known. */
    private reveal: SectionView | null = null;

    constructor(icons: Icons, actions: MenuActions) {
        this.icons = icons;
        this.actions = actions;
        this.notice.clutter_text.line_wrap = true;
        this.scroll = new St.ScrollView({style_class: 'fathom-scroll', child: this.list, x_expand: true, y_expand: true,
            hscrollbar_policy: St.PolicyType.NEVER, overlay_scrollbars: true});
        this.scroll.vadjustment.connect('changed', () => {
            const view = this.reveal;
            this.reveal = null;
            if (view)
                this.showWhole(view.actor);
        });
        this.actor.add_child(this.notice);
        this.actor.add_child(this.scroll);
        this.actor.add_child(this.footer());
    }

    private footer(): St.Widget {
        const footer = new St.BoxLayout({style_class: 'fathom-footer', x_expand: true});
        const {monitor} = this.actions;
        const button = (label: string, icon: string, run: () => void, expand: boolean) => {
            const box = new St.BoxLayout();
            box.add_child(new St.Icon({style_class: 'popup-menu-icon', icon_name: icon}));
            box.add_child(new St.Label({text: label, y_align: Clutter.ActorAlign.CENTER}));
            const actor = new St.Button({style_class: 'popup-menu-item fathom-action', child: box, can_focus: true,
                x_expand: expand, x_align: expand ? Clutter.ActorAlign.START : Clutter.ActorAlign.END, accessible_name: label});
            actor.connect('clicked', run);
            footer.add_child(actor);
        };
        if (monitor)
            button(monitor.name, 'view-list-symbolic', () => monitor.open(), true);
        button(_('Settings'), 'preferences-system-symbolic', () => this.actions.settings(), !monitor);
        return footer;
    }

    rebuild(cards: readonly CardId[], catalog: Catalog, look: MenuLook): void {
        this.list.destroy_all_children();
        const actions: SectionActions = {
            toggle: key => this.toggle(key),
            togglePin: id => this.actions.togglePin(id),
            isPinned: id => this.actions.isPinned(id),
        };
        this.views = sections(cards, catalog).map(section => new SectionView(section, catalog, look, this.icons, actions));
        for (const view of this.views) {
            this.list.add_child(view.actor);
            if (view.section.key === this.open)
                view.expand(false);
        }
    }

    /** Scroll as little as needed; the head stays visible when the section is taller than the menu. */
    private showWhole(actor: Clutter.Actor): void {
        const {value, page_size: page} = this.scroll.vadjustment;
        const {y1, y2} = actor.get_allocation_box();
        if (y2 > value + page)
            this.scroll.vadjustment.value = Math.min(y1, y2 - page);
        else if (y1 < value)
            this.scroll.vadjustment.value = y1;
    }

    toggle(key: string): void {
        this.open = this.open === key ? null : key;
        this.reveal = this.views.find(view => view.section.key === this.open) ?? null;
        for (const view of this.views) {
            if (view.section.key === this.open)
                view.expand(true);
            else if (view.expanded)
                view.collapse();
        }
        this.actions.changed();
    }

    ids(): string[] {
        return this.views.flatMap(view => [...headlineIds(view.section), ...view.detailIds]);
    }

    graphIds(): string[] {
        return this.views.flatMap(view => view.section.graph);
    }

    setHistory(history: Record<string, number[]>): void {
        for (const view of this.views)
            view.setHistory(history);
    }

    update(value: Values, step: boolean): void {
        for (const view of this.views)
            view.update(value, step);
    }

    setLink(link: Link): void {
        const text = {
            ready: '',
            connecting: '',
            missing: _('The Fathom service is not installed. Install the package that came with this extension.'),
            stalled: _('The Fathom service does not answer. Trying again…'),
        }[link];
        this.notice.text = text;
        this.notice.visible = text !== '';
    }
}
