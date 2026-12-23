import assert from 'node:assert/strict';
import test from 'node:test';

import {curves, Series, topOf} from '../src/lib/graph.ts';
import {translate} from '../src/lib/labels.ts';
import {Catalog, headlineIds, iconOf, isInactive, levelOf, search, sections, type MetricRow} from '../src/lib/metrics.ts';
import {fromVitals, metricFor, type VitalsSettings} from '../src/lib/migrate.ts';
import {CARDS} from '../src/lib/settingsSpec.ts';

const row = (id: string, group: string, kind: string, label: string, device = '', source = '',
    limits: [number, number, number] = [NaN, NaN, NaN]): MetricRow => [id, group, kind, label, device, source, ...limits];

const catalog = new Catalog(3, [
    row('cpu.usage', 'cpu', 'percent', 'Usage', '', '', [100, NaN, NaN]),
    row('cpu.core.0.usage', 'cpu', 'percent', 'Core 0'),
    row('cpu.temperature', 'cpu', 'celsius', 'Temperature'),
    row('memory.percent', 'memory', 'percent', 'Usage'),
    row('memory.used', 'memory', 'bytes', 'Used'),
    row('memory.total', 'memory', 'bytes', 'Total'),
    row('net.rx', 'network', 'rate', 'Download'),
    row('net.wlan0.rx', 'network', 'rate', 'Download', 'Wi-Fi'),
    row('temp.average', 'temperature', 'celsius', 'Average'),
    row('temp.maximum', 'temperature', 'celsius', 'Highest'),
    row('temp.nct6798.systin', 'temperature', 'celsius', 'SYSTIN', 'Mainboard', 'nct6798 SYSTIN'),
    row('fan.nct6798.fan1', 'fan', 'rpm', 'Fan 1', 'Mainboard', 'nct6798 fan1'),
    row('gpu.01-00-0.powered', 'gpu', 'count', 'Powered', 'NVIDIA'),
    row('gpu.01-00-0.usage', 'gpu', 'percent', 'Usage', 'NVIDIA'),
    row('gpu.00-02-0.usage', 'gpu', 'percent', 'Usage', 'Intel'),
    row('gpu.00-02-0.powered', 'gpu', 'count', 'Powered', 'Intel'),
    row('battery.bat0.percent', 'battery', 'percent', 'Charge', 'BAT0', 'BAT0', [100, 20, 10]),
    row('battery.bat0.state', 'battery', 'battery-state', 'State', 'BAT0'),
    row('battery.bat0.time', 'battery', 'seconds', 'Time left', 'BAT0'),
    row('battery.mouse.percent', 'battery', 'percent', 'Charge', 'MX Master 3'),
], {'cpu.model': 'Some CPU'});

test('the menu follows the machine', () => {
    const menu = sections(CARDS, catalog);
    assert.deepEqual(menu.map(s => s.key),
        ['cpu', 'memory', 'gpu.01-00-0', 'gpu.00-02-0', 'network', 'sensors', 'battery.bat0', 'battery.mouse']);
    for (const section of menu) {
        for (const id of headlineIds(section))
            assert.ok(catalog.metrics.has(id), id);
    }
    assert.deepEqual(sections(['battery', 'cpu'], catalog).map(s => s.key), ['battery.bat0', 'battery.mouse', 'cpu']);
    assert.deepEqual(menu[5].details.map(m => m.id).slice(0, 2), ['temp.average', 'temp.maximum']);
    assert.deepEqual(menu[0].cores.map(c => c.usage.id), ['cpu.core.0.usage']);
    assert.ok(!menu[2].details.some(m => m.id.endsWith('.powered')));
});

test('notes tell what matters now', () => {
    const note = (key: string, values: Record<string, number>) =>
        sections(CARDS, catalog).find(s => s.key === key)!.note(id => values[id] ?? NaN);
    assert.deepEqual(note('memory', {}), {template: '', ids: []});
    assert.deepEqual(note('memory', {'memory.used': 1, 'memory.total': 2}).ids, ['memory.used', 'memory.total']);
    assert.equal(note('gpu.01-00-0', {'gpu.01-00-0.powered': 0}).template, 'Asleep');
    assert.equal(note('gpu.01-00-0', {'gpu.01-00-0.powered': 1}).template, 'NVIDIA');
    assert.equal(note('battery.bat0', {'battery.bat0.state': 2, 'battery.bat0.time': 60}).template, '%s left');
    assert.equal(note('battery.bat0', {'battery.bat0.state': 1}).template, 'Charging');
    assert.equal(note('battery.mouse', {}).template, '');
});

test('limits work in both directions', () => {
    const battery = {warn: 20, crit: 10}, processor = {warn: 80, crit: 95};
    assert.deepEqual([50, 20, 5, NaN].map(v => levelOf(battery, v)), [0, 1, 2, 0]);
    assert.deepEqual([50, 80, 99].map(v => levelOf(processor, v)), [0, 1, 2]);
    assert.equal(levelOf({warn: NaN, crit: NaN}, 1e9), 0);
    assert.equal(levelOf({warn: NaN, crit: 90}, 95), 2);
});

test('icons, search, silent sensors', () => {
    assert.equal(iconOf('net.wlan0.rx'), 'download');
    assert.equal(iconOf('cpu.temperature', catalog.metrics.get('cpu.temperature')), 'temperature');
    assert.equal(iconOf('fan.gone.fan1'), 'fan');
    assert.equal(iconOf('swap.used'), 'memory');
    assert.deepEqual(search(catalog.metrics.values(), 'wi-fi down').map(m => m.id), ['net.wlan0.rx']);
    assert.ok(isInactive(catalog.metrics.get('fan.nct6798.fan1')!, 0));
    assert.ok(!isInactive(catalog.metrics.get('cpu.usage')!, 0));
});

test('numbers in names are translated around', () => {
    const vi = (text: string) => ({'Core %d': 'Nhân %d', 'Usage': 'Mức dùng'})[text] ?? text;
    assert.equal(translate('Core 12', vi), 'Nhân 12');
    assert.equal(translate('Usage', vi), 'Mức dùng');
    assert.equal(translate('KIOXIA 2', vi), 'KIOXIA 2');
});

test('graphs', () => {
    const series = new Series(4, [1, 2]);
    series.push(3);
    assert.deepEqual(series.values, [NaN, 1, 2, 3]);
    assert.equal(topOf([[1, NaN, 5]], NaN, 100), 100);
    assert.equal(topOf([[1, 120]], 100, 1), 120);
    assert.deepEqual(curves([NaN, 0, 5, NaN, 20], 10), [[[0.25, 1], [0.5, 0.5]], [[1, 0]]]);
});

test('settings of Vitals', () => {
    const vitals: VitalsSettings = {
        'hot-sensors': ['_memory_usage_', '_temperature_nct6798_systin_', '_processor_core_0_', '_battery_percentage_',
            '__temperature_avg__', '_storage_free_', '_memory_usage_'],
        'position-in-panel': 1, 'update-time': 5, 'unit': 0, 'use-higher-precision': false, 'hide-icons': false,
        'fixed-widths': true, 'network-speed-format': 1, 'memory-measurement': 1, 'monitor-cmd': 'resources',
    };
    const config = fromVitals(vitals, catalog);
    assert.deepEqual(config.pinned,
        ['memory.percent', 'temp.nct6798.systin', 'cpu.core.0.usage', 'battery.bat0.percent', 'temp.average']);
    assert.equal(config['panel-box'], 'center');
    assert.equal(config['panel-index'], -1);
    assert.equal(config['network-unit'], 'bits');
    assert.equal(config['monitor-app'], 'resources');
    assert.deepEqual(fromVitals({...vitals, 'hot-sensors': ['_nothing_here_']}, catalog), {});
    assert.equal(metricFor('_fan_nct6798_fan1_', catalog), 'fan.nct6798.fan1');
});
