/**
 * Error boundaries. Every callback the shell can call into (signal
 * handlers, timers, vfuncs doing real work) goes through guard() so an
 * exception is logged and reported to the error sink instead of
 * leaving the panel half-updated or propagating into GNOME Shell.
 */

import {log} from './log.ts';

export type Severity = 'minor' | 'fatal';
export type ErrorSink = (context: string, error: unknown, severity: Severity) => void;

let sink: ErrorSink | null = null;

export function setErrorSink(next: ErrorSink | null): void {
    sink = next;
}

export function reportError(context: string, error: unknown, severity: Severity = 'minor'): void {
    log.error(context, error);
    try {
        sink?.(context, error, severity);
    } catch (e) {
        log.error('error sink', e);
    }
}

/** Wrap `fn`; on exception report it and return `fallback`. */
export function guard<A extends unknown[], R>(context: string, fn: (...args: A) => R,
    fallback?: R, severity: Severity = 'minor'): (...args: A) => R {
    return (...args: A): R => {
        try {
            const result = fn(...args);
            if (result instanceof Promise) {
                result.catch((e: unknown) => reportError(context, e, severity));
            }
            return result;
        } catch (e) {
            reportError(context, e, severity);
            return fallback as R;
        }
    };
}

/** Run `fn` now inside an error boundary. */
export function attempt<R>(context: string, fn: () => R, fallback?: R,
    severity: Severity = 'minor'): R {
    return guard(context, fn, fallback, severity)();
}

/** Like attempt() but silent: for best-effort cleanup of possibly-dead objects. */
export function quietly(fn: () => void): void {
    try {
        fn();
    } catch {
        // Intentionally ignored: object already disposed.
    }
}
