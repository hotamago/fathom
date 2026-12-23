/** Numbers behind the graphs. Pure module: no GJS imports. */

/** The last `size` values of a metric, oldest first; NaN where there was none. */
export class Series {
    readonly size: number;
    private points: number[];

    constructor(size: number, points: readonly number[] = []) {
        this.size = size;
        const last = points.slice(-size);
        this.points = [...new Array<number>(size - last.length).fill(NaN), ...last];
    }

    push(value: number): void {
        this.points.shift();
        this.points.push(value);
    }

    get values(): readonly number[] {
        return this.points;
    }
}

/** Smallest top that a graph without a natural limit has, so that noise stays flat. */
export function floorOf(kind: string): number {
    return {rate: 64 * 1024, celsius: 100, percent: 100, hertz: 1e9, load: 1}[kind] ?? 1;
}

/** Value at the upper edge of a graph. */
export function topOf(series: readonly (readonly number[])[], fixed: number, floor: number): number {
    let highest = 0;
    for (const values of series) {
        for (const value of values) {
            if (value > highest)
                highest = value;
        }
    }
    if (Number.isFinite(fixed) && fixed > 0)
        return Math.max(fixed, highest);
    return Math.max(floor, highest * 1.1);
}

/** Runs of neighbouring values as [x, y] in 0…1, y growing downwards. Gaps split them. */
export function curves(values: readonly number[], top: number): [number, number][][] {
    const out: [number, number][][] = [];
    let run: [number, number][] = [];
    values.forEach((value, i) => {
        if (Number.isFinite(value)) {
            run.push([values.length > 1 ? i / (values.length - 1) : 1, 1 - Math.min(1, Math.max(0, value / top))]);
        } else if (run.length) {
            out.push(run);
            run = [];
        }
    });
    if (run.length)
        out.push(run);
    return out;
}
