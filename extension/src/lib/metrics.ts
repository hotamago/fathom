/** What the service measures, and how the menu groups it. Pure module: no GJS imports. */

import type {CardId} from './settingsSpec.ts';

export interface Metric {
    id: string;
    group: string;
    kind: string;
    label: string;
    device: string;
    source: string;
    max: number;
    warn: number;
    crit: number;
}
export type MetricRow = [string, string, string, string, string, string, number, number, number];
export type Values = (id: string) => number;

export class Catalog {
    readonly generation: number;
    readonly metrics = new Map<string, Metric>();
    readonly info: Record<string, string>;

    constructor(generation: number, rows: MetricRow[], info: Record<string, string>) {
        this.generation = generation;
        this.info = info;
        for (const [id, group, kind, label, device, source, max, warn, crit] of rows)
            this.metrics.set(id, {id, group, kind, label, device, source, max, warn, crit});
    }

    list(...groups: string[]): Metric[] {
        return [...this.metrics.values()].filter(m => groups.includes(m.group));
    }

    /** `ids` that this machine has. */
    known(...ids: string[]): string[] {
        return ids.filter(id => this.metrics.has(id));
    }
}

/** 0 = fine, 1 = warning, 2 = critical. Low values are the bad ones when `crit` is below `warn`. */
export function levelOf({warn, crit}: Pick<Metric, 'warn' | 'crit'>, value: number): 0 | 1 | 2 {
    if (!Number.isFinite(value))
        return 0;
    const low = crit < warn;
    const beyond = (limit: number) => Number.isFinite(limit) && (low ? value <= limit : value >= limit);
    return beyond(crit) ? 2 : beyond(warn) ? 1 : 0;
}

const GROUP_ICONS: Record<string, string> = {
    cpu: 'cpu', memory: 'memory', gpu: 'gpu', network: 'network', storage: 'storage', temperature: 'temperature',
    fan: 'fan', voltage: 'power', power: 'power', battery: 'battery', system: 'system',
};

/** Name of the icon for a metric, also for one that this machine lacks at the moment. */
export function iconOf(id: string, metric?: Metric): string {
    if (/^net\..*rx/.test(id))
        return 'download';
    if (/^net\..*tx/.test(id))
        return 'upload';
    switch (metric?.kind) {
    case 'celsius':
        return 'temperature';
    case 'rpm':
        return 'fan';
    case 'watt': case 'volt': case 'ampere':
        return 'power';
    }
    const [head] = id.split('.');
    const byId: Record<string, string> = {
        swap: 'memory', zram: 'memory', net: 'network', wifi: 'network', disk: 'storage', fs: 'storage',
        temp: 'temperature', volt: 'power', current: 'power',
    };
    return GROUP_ICONS[metric?.group ?? byId[head] ?? head] ?? 'system';
}

const CARD_GROUPS: Record<CardId, string[]> = {
    cpu: ['cpu'], memory: ['memory'], gpu: ['gpu'], network: ['network'], storage: ['storage'],
    sensors: ['temperature', 'fan', 'power', 'voltage'], battery: ['battery'], system: ['system'],
};

/** Text with `%s` for each id, in order. Without ids it is shown as it is. */
export interface Note {template: string; ids: string[]}

/** One foldable entry of the menu: a headline, a small graph, and rows when it is unfolded. */
export interface Section {
    key: string;
    icon: string;
    title: string;
    /** Shown large. */
    value: string;
    /** Shown small: the first of these that is above zero. */
    second: string[];
    prefixes: [string, string];
    graph: string[];
    /** Top of the graph; NaN = follow the highest value. */
    top: number;
    /** Metrics that {@link note} needs. */
    noteIds: string[];
    note: (value: Values) => Note;
    details: Metric[];
    /** Processor only: load and frequency of each core. */
    cores: Core[];
}
export interface Core {usage: Metric; frequency: Metric | undefined}

const plain = (template: string): Note => ({template, ids: []});

function batteryNote(prefix: string): (value: Values) => Note {
    const time = `${prefix}.time`;
    return value => {
        const known = value(time) > 0;
        switch (value(`${prefix}.state`)) {
        case 1:
            return known ? {template: 'Full in %s', ids: [time]} : plain('Charging');
        case 2:
            return known ? {template: '%s left', ids: [time]} : plain('Discharging');
        case 3:
            return plain('Not charging');
        case 4:
            return plain('Full');
        default:
            return plain('');
        }
    };
}

function devices(metrics: Metric[], depth: number): Map<string, Metric[]> {
    const out = new Map<string, Metric[]>();
    for (const metric of metrics) {
        const prefix = metric.id.split('.').slice(0, depth).join('.');
        const list = out.get(prefix);
        if (list)
            list.push(metric);
        else
            out.set(prefix, [metric]);
    }
    return out;
}

/** Sums first, then the processor, then the rest; temperatures lead within each device. */
function byDevice(metrics: Metric[]): Metric[] {
    const names = [...new Set(['', 'Processor', ...metrics.map(m => m.device)])];
    const order = new Map(names.map((name, i) => [name, i]));
    const rank = (m: Metric) => order.get(m.device)! * 10 + CARD_GROUPS.sensors.indexOf(m.group);
    return [...metrics].sort((a, b) => rank(a) - rank(b));
}

function sectionsOf(card: CardId, catalog: Catalog): Section[] {
    const details = catalog.list(...CARD_GROUPS[card]);
    const make = (part: Partial<Section> & Pick<Section, 'title' | 'value'>): Section => {
        const noteIds = part.noteIds ?? [];
        return {
            key: card, icon: card, prefixes: ['', ''], top: 100, details, cores: [],
            graph: catalog.known(part.value),
            ...part,
            second: catalog.known(...part.second ?? []),
            noteIds: catalog.known(...noteIds),
            note: part.note ?? (() => plain('')),
        };
    };
    const template = (text: string, ...ids: string[]) => ({
        noteIds: ids,
        note: (value: Values) => ids.every(id => Number.isFinite(value(id))) ? {template: text, ids} : plain(''),
    });
    switch (card) {
    case 'cpu':
        return [make({title: 'Processor', value: 'cpu.usage', second: ['cpu.temperature'],
            details: details.filter(m => !m.id.startsWith('cpu.core.')),
            cores: details.filter(m => /^cpu\.core\.\d+\.usage$/.test(m.id))
                .map(usage => ({usage, frequency: catalog.metrics.get(usage.id.replace(/usage$/, 'frequency'))})),
            note: () => plain(catalog.info['cpu.model'] ?? '')})];
    case 'memory':
        return [make({title: 'Memory', value: 'memory.percent', second: ['swap.percent'], prefixes: ['', 'Swap '],
            ...template('%s of %s', 'memory.used', 'memory.total')})];
    case 'network':
        return [make({title: 'Network', value: 'net.rx', second: ['net.tx'], prefixes: ['↓ ', '↑ '],
            graph: catalog.known('net.rx', 'net.tx'), top: NaN, ...template('Wi-Fi %s', 'wifi.quality')})];
    case 'storage':
        return [make({title: 'Storage', value: 'disk.read', second: ['disk.write'], prefixes: ['R ', 'W '],
            graph: catalog.known('disk.read', 'disk.write'), top: NaN,
            ...template('%s free of %s', 'fs.root.free', 'fs.root.total')})];
    case 'sensors':
        return [make({title: 'Sensors', icon: 'temperature', value: 'temp.maximum', details: byDevice(details),
            second: catalog.list('fan').map(m => m.id), ...template('Average %s', 'temp.average')})];
    case 'system':
        return [make({title: 'System', value: 'load.1', prefixes: ['Load ', ''],
            top: catalog.metrics.get('load.1')?.warn ?? NaN, ...template('Up for %s', 'system.uptime')})];
    case 'gpu': {
        const cards = devices(details, 2);
        return [...cards].map(([prefix, metrics]) => {
            const name = metrics[0].device.replace(/^NVIDIA (?=\w+ )/, '');
            const powered = `${prefix}.powered`;
            return make({key: prefix, icon: 'gpu', title: 'Graphics', details: metrics.filter(m => m.id !== powered),
                value: catalog.known(`${prefix}.usage`, `${prefix}.clock`)[0] ?? powered,
                second: [`${prefix}.temperature`, `${prefix}.power`], noteIds: [powered],
                top: catalog.metrics.has(`${prefix}.usage`) ? 100 : NaN,
                note: value => plain(value(powered) === 0 ? 'Asleep' : name)});
        });
    }
    case 'battery':
        return [...devices(details, 2)].map(([prefix, metrics]) =>
            make({key: prefix, icon: 'battery', title: metrics.length > 1 ? 'Battery' : metrics[0].device, details: metrics,
                value: `${prefix}.percent`, second: [`${prefix}.power`],
                noteIds: [`${prefix}.state`, `${prefix}.time`], note: batteryNote(prefix)}));
    }
}

/** The menu for this machine: cards without anything to show are left out. */
export function sections(cards: readonly CardId[], catalog: Catalog): Section[] {
    return cards.flatMap(card => sectionsOf(card, catalog)).filter(s => catalog.metrics.has(s.value));
}

/** Everything a folded section shows. */
export function headlineIds(section: Section): string[] {
    return [section.value, ...section.second, ...section.graph, ...section.noteIds];
}

/** Sensors that report nothing: unconnected fans, inputs without a wire, the signal of a network that is off. */
export function isInactive(metric: Metric, value: number): boolean {
    // Speeds and loads need two readings, they come a moment later.
    if (Number.isNaN(value) && (!['rate', 'percent'].includes(metric.kind) || metric.id.startsWith('wifi.')))
        return true;
    return ['rpm', 'celsius', 'volt', 'ampere'].includes(metric.kind) && !(value > 0);
}

/** Metrics whose id or name contains all words of `query`. */
export function search(metrics: Iterable<Metric>, query: string): Metric[] {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    return [...metrics].filter(m => {
        const text = `${m.device} ${m.label} ${m.id}`.toLowerCase();
        return words.every(word => text.includes(word));
    });
}
