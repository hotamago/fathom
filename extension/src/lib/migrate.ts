/** Takes over the settings of the Vitals extension. Pure module: no GJS imports. */

import type {Catalog} from './metrics.ts';
import type {Config} from './settingsSpec.ts';

export interface VitalsSettings {
    'hot-sensors': string[];
    'position-in-panel': number;
    'update-time': number;
    'unit': number;
    'use-higher-precision': boolean;
    'hide-icons': boolean;
    'fixed-widths': boolean;
    'network-speed-format': number;
    'memory-measurement': number;
    'monitor-cmd': string;
}

const FIXED: Record<string, string> = {
    _memory_usage_: 'memory.percent',
    '_memory-group_memory_': 'memory.percent',
    _memory_allocated_: 'memory.used',
    _memory_available_: 'memory.available',
    _memory_cached_: 'memory.cached',
    _memory_free_: 'memory.free',
    _memory_physical_: 'memory.total',
    _memory_swap_usage_: 'swap.percent',
    _memory_swap_used_: 'swap.used',
    _memory_swap_total_: 'swap.total',
    _processor_usage_: 'cpu.usage',
    '_processor-group_processor_': 'cpu.usage',
    _processor_frequency_: 'cpu.frequency',
    _processor_max_frequency_: 'cpu.frequency.highest',
    _system_load_1m_: 'load.1',
    '_system-group_system_': 'load.1',
    _system_load_5m_: 'load.5',
    _system_load_15m_: 'load.15',
    _system_uptime_: 'system.uptime',
    _system_threads_active_: 'system.running',
    _system_threads_total_: 'system.threads',
    _system_open_files_: 'system.files',
    _network_wifi_link_quality_: 'wifi.quality',
    _network_wifi_signal_level_: 'wifi.signal',
    '__network-rx_max__': 'net.rx',
    '__network-tx_max__': 'net.tx',
    _storage_read_rate_: 'disk.read',
    _storage_write_rate_: 'disk.write',
    '_storage_used_%_': 'fs.root.percent',
    _storage_used_: 'fs.root.used',
    _storage_free_: 'fs.root.free',
    '_storage-group_storage_': 'fs.root.free',
    _storage_total_: 'fs.root.total',
    __temperature_avg__: 'temp.average',
    __temperature_max__: 'temp.maximum',
    _temperature_processor_0_: 'cpu.temperature',
};
const BATTERY: Record<string, string> = {
    percentage: 'percent', state: 'state', power_rate: 'power', battery: 'power', time_left: 'time', cycles: 'cycles',
    voltage: 'voltage', capacity: 'health', 'energy_(now)': 'energy', 'energy_(full)': 'energy.full',
};
const SENSORS: Record<string, string> = {temperature: 'temperature', fan: 'fan', voltage: 'voltage'};

function squash(text: string): string {
    return text.toLowerCase().replace(/[^a-z0-9]+/g, '');
}

/** Our id for a sensor pinned in Vitals, if this machine has it. */
export function metricFor(key: string, catalog: Catalog): string | null {
    const have = (id: string | undefined) => id !== undefined && catalog.metrics.has(id) ? id : null;
    if (key in FIXED)
        return have(FIXED[key]);
    const core = /^_processor_core_(\d+)_$/.exec(key);
    if (core)
        return have(`cpu.core.${core[1]}.usage`);
    const network = /^_network-(rx|tx)_(.+)_(rx|tx)_$/.exec(key);
    if (network)
        return have(`net.${network[2]}.${network[1]}`);
    const [, type, name] = /^_([a-z]+)(?:-group)?_(.+)_$/.exec(key) ?? [];
    if (type === 'battery') {
        const field = BATTERY[name];
        const charge = catalog.list('battery').find(m => m.id.endsWith('.state'))?.id.replace(/\.state$/, '');
        return field && charge ? have(`${charge}.${field}`) : null;
    }
    if (type in SENSORS) {
        // Vitals names a sensor "<chip> <label>", the service keeps both.
        const wanted = squash(name);
        const match = catalog.list(SENSORS[type]).find(m => squash(m.source) === wanted);
        return match?.id ?? null;
    }
    return null;
}

/** Settings that give the same top bar as Vitals had. Empty when nothing was pinned there that exists here. */
export function fromVitals(vitals: VitalsSettings, catalog: Catalog): Partial<Config> {
    const pinned = [...new Set(vitals['hot-sensors'].flatMap(key => metricFor(key, catalog) ?? []))];
    if (!pinned.length)
        return {};
    const position = vitals['position-in-panel'];
    return {
        'pinned': pinned,
        'panel-box': ([, 'center', 'right', , 'right'] as const)[position] ?? 'left',
        // "Far left" and "right" are the first place of their part, the others the last one.
        'panel-index': position === 2 || position === 3 ? 0 : -1,
        'panel-interval': Math.min(60, Math.max(1, vitals['update-time'])),
        'temperature-unit': vitals['unit'] === 1 ? 'fahrenheit' : 'celsius',
        'extra-digit': vitals['use-higher-precision'],
        'show-icons': !vitals['hide-icons'],
        'fixed-width': vitals['fixed-widths'],
        'network-unit': vitals['network-speed-format'] === 1 ? 'bits' : 'bytes',
        'size-unit': vitals['memory-measurement'] === 1 ? 'decimal' : 'binary',
        // The default there is a program that may not be installed: leave it to our own search.
        'monitor-app': vitals['monitor-cmd'] === 'gnome-system-monitor' ? '' : vitals['monitor-cmd'],
    };
}
