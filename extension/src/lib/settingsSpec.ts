/**
 * Single source of truth for every GSettings key. `npm run gen:schema` writes
 * the schema and docs/SETTINGS.md from it. Pure module (no GJS imports).
 */

interface Base {summary: string}
export interface BoolSpec extends Base {type: 'b'; default: boolean}
export interface IntSpec extends Base {type: 'i'; default: number; min: number; max: number}
export interface EnumSpec extends Base {type: 's'; default: string; choices: readonly string[]}
export interface TextSpec extends Base {type: 's'; default: string; choices?: undefined}
export interface ListSpec extends Base {type: 'as'; default: readonly string[]}
export type KeySpec = BoolSpec | IntSpec | EnumSpec | TextSpec | ListSpec;

export const SCHEMA_ID = 'org.gnome.shell.extensions.fathom';

export const CARDS = ['cpu', 'memory', 'gpu', 'network', 'storage', 'sensors', 'battery', 'system'] as const;
export type CardId = (typeof CARDS)[number];

export const SETTINGS = {
    'pinned': {type: 'as', default: ['cpu.usage', 'memory.percent', 'net.rx'],
        summary: 'Metrics shown in the top bar, in order'},
    'panel-box': {type: 's', default: 'right', choices: ['left', 'center', 'right'],
        summary: 'Part of the top bar that holds Fathom'},
    'panel-index': {type: 'i', default: 0, min: -1, max: 50,
        summary: 'Place inside that part (0 = first, -1 = last)'},
    'panel-interval': {type: 'i', default: 2, min: 1, max: 60,
        summary: 'Seconds between updates of the top bar'},
    'menu-interval': {type: 'i', default: 1, min: 1, max: 60,
        summary: 'Seconds between updates while the menu is open'},
    'show-icons': {type: 'b', default: true,
        summary: 'Show an icon next to each value in the top bar'},
    'fixed-width': {type: 'b', default: true,
        summary: 'Reserve room for the widest value, so the top bar does not move'},
    'highlight': {type: 'b', default: true,
        summary: 'Color values that reach their warning or critical limit'},
    'extra-digit': {type: 'b', default: false,
        summary: 'Show one more digit after the decimal point'},
    'temperature-unit': {type: 's', default: 'celsius', choices: ['celsius', 'fahrenheit'],
        summary: 'Unit of temperatures'},
    'network-unit': {type: 's', default: 'bytes', choices: ['bytes', 'bits'],
        summary: 'Count network traffic in bytes or bits'},
    'size-unit': {type: 's', default: 'binary', choices: ['binary', 'decimal'],
        summary: 'Sizes in GiB (1024) or GB (1000)'},
    'hide-inactive': {type: 'b', default: true,
        summary: 'Hide sensors that report nothing, such as unconnected fans'},
    'cards': {type: 'as', default: [...CARDS],
        summary: 'Cards in the menu, in order'},
    'pause-in-fullscreen': {type: 'b', default: true,
        summary: 'Stop measuring while a fullscreen window covers the top bar'},
    'monitor-app': {type: 's', default: '',
        summary: 'Desktop file id or command of the system monitor to open (empty = find one)'},
    'vitals-imported': {type: 'b', default: false,
        summary: 'Settings of the Vitals extension were already taken over'},
    'debug-logging': {type: 'b', default: false,
        summary: 'Verbose logging to the journal'},
} as const satisfies Record<string, KeySpec>;

export type SettingKey = keyof typeof SETTINGS;
type ValueOf<S> = S extends {type: 'b'} ? boolean
    : S extends {type: 'i'} ? number
        : S extends {type: 's'; choices: readonly (infer C)[]} ? C
            : S extends {type: 's'} ? string
                : S extends {type: 'as'} ? string[] : never;
export type SettingValue<K extends SettingKey> = ValueOf<(typeof SETTINGS)[K]>;
export type Config = {[K in SettingKey]: SettingValue<K>};
export const SETTING_KEYS = Object.keys(SETTINGS) as SettingKey[];

/** Clamp/validate a raw value; invalid values fall back to the default. */
export function sanitize<K extends SettingKey>(key: K, raw: unknown): SettingValue<K> {
    const spec: KeySpec = SETTINGS[key];
    const pick = (): unknown => {
        switch (spec.type) {
        case 'b':
            return typeof raw === 'boolean' ? raw : spec.default;
        case 'i': {
            const n = typeof raw === 'number' && Number.isFinite(raw) ? Math.round(raw) : spec.default;
            return Math.min(spec.max, Math.max(spec.min, n));
        }
        case 's':
            if (typeof raw !== 'string')
                return spec.default;
            return !spec.choices || spec.choices.includes(raw) ? raw : spec.default;
        case 'as':
            return Array.isArray(raw)
                ? [...new Set(raw.filter(v => typeof v === 'string' && v))] : [...spec.default];
        }
    };
    return pick() as SettingValue<K>;
}
