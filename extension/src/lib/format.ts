/**
 * Turns a metric value into text, for the top bar and the menu. Pure module: no GJS imports, and no `Intl`, which is
 * too slow to run for every value on every tick.
 */

export interface FormatOptions {
    extraDigit: boolean;
    temperatureUnit: 'celsius' | 'fahrenheit';
    networkUnit: 'bytes' | 'bits';
    sizeUnit: 'binary' | 'decimal';
}
export interface Formatted {value: string; unit: string}

/** Shown when there is no value: an en dash. */
export const UNKNOWN = '–';

const SIZES = {
    binary: {base: 1024, units: ['KiB', 'MiB', 'GiB', 'TiB', 'PiB']},
    decimal: {base: 1000, units: ['KB', 'MB', 'GB', 'TB', 'PB']},
} as const;
const BITS = {base: 1000, units: ['Kbps', 'Mbps', 'Gbps', 'Tbps', 'Pbps']} as const;

function fixed(value: number, digits: number): string {
    const text = value.toFixed(digits);
    // "-0" and "-0.0" are zero.
    return text.startsWith('-') && Number(text) === 0 ? text.slice(1) : text;
}

function scaled(value: number, scale: {base: number; units: readonly string[]}, extra: number): Formatted {
    let shown = value / scale.base;
    let i = 0;
    // 999.5 would show as four digits: the next unit says it better.
    while (shown >= 999.5 && i < scale.units.length - 1) {
        shown /= scale.base;
        i++;
    }
    const digits = i === 0 ? 0 : (shown < 99.95 ? 1 : 0) + extra;
    return {value: fixed(shown, digits), unit: scale.units[i]};
}

export function formatDuration(seconds: number): string {
    if (!Number.isFinite(seconds) || seconds < 0)
        return UNKNOWN;
    const total = Math.floor(seconds);
    const minutes = Math.floor(total / 60);
    const hours = Math.floor(minutes / 60);
    const two = (n: number) => String(n).padStart(2, '0');
    if (total < 60)
        return `${total}s`;
    if (hours === 0)
        return `${minutes}m`;
    if (hours < 24)
        return `${hours}h ${two(minutes % 60)}m`;
    return `${Math.floor(hours / 24)}d ${two(hours % 24)}h`;
}

export function formatValue(kind: string, value: number, options: FormatOptions): Formatted {
    if (!Number.isFinite(value))
        return {value: UNKNOWN, unit: ''};
    const extra = options.extraDigit ? 1 : 0;
    switch (kind) {
    case 'percent':
        return {value: fixed(value, extra), unit: '%'};
    case 'bytes':
        return scaled(value, SIZES[options.sizeUnit], extra);
    case 'rate': {
        if (options.networkUnit === 'bits')
            return scaled(value * 8, BITS, extra);
        const {value: text, unit} = scaled(value, SIZES[options.sizeUnit], extra);
        return {value: text, unit: `${unit}/s`};
    }
    case 'celsius':
        return options.temperatureUnit === 'fahrenheit'
            ? {value: fixed(value * 1.8 + 32, extra), unit: '°F'} : {value: fixed(value, extra), unit: '°C'};
    case 'rpm':
        return {value: fixed(value, 0), unit: 'rpm'};
    case 'volt':
        return {value: fixed(value, 2 + extra), unit: 'V'};
    case 'ampere':
        return {value: fixed(value, 2 + extra), unit: 'A'};
    case 'watt':
        return {value: fixed(value, (value < 99.95 ? 1 : 0) + extra), unit: 'W'};
    case 'watt-hour':
        return {value: fixed(value, 1 + extra), unit: 'Wh'};
    case 'hertz':
        return value < 999.5e6
            ? {value: fixed(value / 1e6, 0), unit: 'MHz'} : {value: fixed(value / 1e9, 1 + extra), unit: 'GHz'};
    case 'seconds':
        return {value: formatDuration(value), unit: ''};
    case 'load':
        return {value: fixed(value, 2 + extra), unit: ''};
    case 'ratio':
        return {value: fixed(value, 1 + extra), unit: '×'};
    case 'dbm':
        return {value: fixed(value, 0), unit: 'dBm'};
    default:
        return {value: fixed(value, 0), unit: ''};
    }
}

function join({value, unit}: Formatted): string {
    if (!unit)
        return value;
    return unit === '%' || unit === '×' ? value + unit : `${value}\u00a0${unit}`;
}

export function formatText(kind: string, value: number, options: FormatOptions): string {
    return join(formatValue(kind, value, options));
}

/** Values whose texts are as long as anything seen in practice, for each kind. */
const WIDEST: Record<string, readonly number[]> = {
    percent: [100],
    bytes: [88.8 * 1024 ** 2, 888 * 1024 ** 2],
    rate: [88.8 * 1024 ** 2, 888 * 1024 ** 2],
    celsius: [100],
    rpm: [8888],
    volt: [88.88],
    ampere: [8.88],
    watt: [88.8, 888],
    'watt-hour': [88.8],
    hertz: [888e6, 8.8e9],
    seconds: [88 * 86400 + 20 * 3600],
    load: [88.88],
    ratio: [88.8],
    count: [8888],
    dbm: [-88],
};

/** Texts to reserve room for, so that the top bar keeps its width. Digits all have the same width there. */
export function widestTexts(kind: string, options: FormatOptions): string[] {
    return (WIDEST[kind] ?? [8888]).map(value => formatText(kind, value, options));
}
