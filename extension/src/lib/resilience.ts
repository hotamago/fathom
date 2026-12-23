/** Pure building blocks for fault tolerance. Time is injected, so tests are deterministic. */

/** Allows one message per key per interval; counts what it suppressed. */
export class RateLimiter {
    private readonly intervalMs: number;
    private readonly last = new Map<string, number>();
    private readonly suppressed = new Map<string, number>();

    constructor(intervalMs: number) {
        this.intervalMs = intervalMs;
    }

    /** Returns the number of suppressed messages since the last allowed one, or -1 to drop. */
    check(key: string, now: number): number {
        const prev = this.last.get(key);
        if (prev !== undefined && now - prev < this.intervalMs) {
            this.suppressed.set(key, (this.suppressed.get(key) ?? 0) + 1);
            return -1;
        }
        this.last.set(key, now);
        const count = this.suppressed.get(key) ?? 0;
        this.suppressed.delete(key);
        if (this.last.size > 500)
            this.last.clear();
        return count;
    }
}

/** Delays between attempts to reach the service: 0.5 s, doubling up to 30 s. */
export class Backoff {
    private failures = 0;

    next(): number {
        return Math.min(30_000, 500 * 2 ** Math.min(this.failures++, 10));
    }

    reset(): void {
        this.failures = 0;
    }
}
