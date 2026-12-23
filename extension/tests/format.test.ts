import assert from 'node:assert/strict';
import test from 'node:test';

import {formatDuration, formatText, widestTexts, type FormatOptions} from '../src/lib/format.ts';

const plain: FormatOptions =
    {extraDigit: false, temperatureUnit: 'celsius', networkUnit: 'bytes', sizeUnit: 'binary'};
const KIB = 1024, MIB = KIB * 1024, GIB = MIB * 1024;

function check(options: Partial<FormatOptions>, cases: [string, number, string][]): void {
    for (const [kind, value, expected] of cases)
        assert.equal(formatText(kind, value, {...plain, ...options}).replace('\u00a0', ' '), expected, `${kind} ${value}`);
}

test('each kind of value', () => {
    check({}, [
        ['percent', 7.4, '7%'], ['percent', -0.2, '0%'], ['percent', NaN, '–'], ['percent', Infinity, '–'],
        ['bytes', 0, '0 KiB'], ['bytes', 12.34 * GIB, '12.3 GiB'], ['bytes', 640 * MIB, '640 MiB'],
        ['bytes', 1023.7 * MIB, '1.0 GiB'], ['bytes', 999.6 * KIB, '1.0 MiB'],
        ['rate', 0, '0 KiB/s'], ['rate', 100, '0 KiB/s'], ['rate', 1.5 * MIB, '1.5 MiB/s'],
        ['celsius', 45.6, '46 °C'], ['rpm', 1234.4, '1234 rpm'], ['volt', 1.04, '1.04 V'], ['ampere', 0.5, '0.50 A'],
        ['watt', 5.25, '5.3 W'], ['watt', 220.4, '220 W'], ['watt-hour', 51.88, '51.9 Wh'],
        ['hertz', 800e6, '800 MHz'], ['hertz', 3.52e9, '3.5 GHz'], ['hertz', 999.9e6, '1.0 GHz'],
        ['load', 1.234, '1.23'], ['ratio', 3.96, '4.0×'], ['count', 1234, '1234'], ['dbm', -52, '-52 dBm'],
        ['seconds', 3600, '1h 00m'], ['something new', 3.7, '4'],
    ]);
});

test('options', () => {
    check({extraDigit: true}, [['percent', 7.44, '7.4%'], ['bytes', 12.345 * GIB, '12.35 GiB'], ['bytes', 5 * KIB, '5 KiB']]);
    check({temperatureUnit: 'fahrenheit'}, [['celsius', 100, '212 °F']]);
    check({sizeUnit: 'decimal'}, [['bytes', 999.96e3, '1.0 MB'], ['rate', 2.5e6, '2.5 MB/s']]);
    check({networkUnit: 'bits'}, [['rate', 0, '0 Kbps'], ['rate', 1.25e6, '10.0 Mbps'], ['bytes', GIB, '1.0 GiB']]);
});

test('durations', () => {
    const cases: [number, string][] = [[0, '0s'], [59.9, '59s'], [60, '1m'], [3599, '59m'], [3600, '1h 00m'],
        [86399, '23h 59m'], [86400, '1d 00h'], [-1, '–'], [NaN, '–']];
    for (const [seconds, expected] of cases)
        assert.equal(formatDuration(seconds), expected);
});

test('reserved room is enough for everyday values', () => {
    const samples: Record<string, number[]> = {
        percent: [0, 9.9, 55.5, 100], bytes: [0, 5 * KIB, 999 * KIB, 99.9 * MIB, 999 * GIB, 12.3 * GIB],
        rate: [0, 5 * KIB, 999 * KIB, 99.9 * MIB, 999 * MIB, 1.1 * GIB], celsius: [5, 45, 100], rpm: [0, 900, 4800],
        volt: [0.9, 12.1], watt: [0.5, 99.9, 350], hertz: [400e6, 5.8e9], load: [0.1, 24.5], seconds: [59, 86399, 5e6],
    };
    for (const extraDigit of [false, true]) {
        for (const networkUnit of ['bytes', 'bits'] as const) {
            const options = {...plain, extraDigit, networkUnit};
            for (const [kind, values] of Object.entries(samples)) {
                const room = Math.max(...widestTexts(kind, options).map(t => t.length));
                for (const value of values)
                    assert.ok(formatText(kind, value, options).length <= room, `${kind} ${value}`);
            }
        }
    }
});
