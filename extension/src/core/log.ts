import GLib from 'gi://GLib';

import {RateLimiter} from '../lib/resilience.ts';

const PREFIX = '[Fathom]';
const limiter = new RateLimiter(10_000);
let debugEnabled = false;

export function setDebugLogging(enabled: boolean): void {
    debugEnabled = enabled;
}

export function nowMs(): number {
    return GLib.get_monotonic_time() / 1000;
}

function describe(error: unknown): string {
    if (error instanceof Error)
        return `${error.name}: ${error.message}\n${error.stack ?? ''}`;
    return String(error);
}

/**
 * Journal logging. Read with:
 *   journalctl --user -f -o cat /usr/bin/gnome-shell | grep 'Fathom'
 */
export const log = {
    debug(...args: unknown[]): void {
        if (debugEnabled)
            console.log(PREFIX, ...args);
    },
    info(...args: unknown[]): void {
        console.log(PREFIX, ...args);
    },
    warn(...args: unknown[]): void {
        console.warn(PREFIX, ...args);
    },
    /** Rate-limited per (context, message) so a hot error cannot flood the journal. */
    error(context: string, error: unknown): void {
        const message = error instanceof Error ? error.message : String(error);
        const suppressed = limiter.check(`${context}|${message}`, nowMs());
        if (suppressed < 0)
            return;
        const note = suppressed > 0 ? ` (+${suppressed} identical errors suppressed)` : '';
        console.error(`${PREFIX} ${context}${note}: ${describe(error)}`);
    },
};
