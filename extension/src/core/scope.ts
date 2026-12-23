/**
 * Scope: owns every resource a component acquires (signal connections,
 * GLib sources, compositor laters, child scopes, arbitrary disposers) and
 * releases all of them, in reverse order, on destroy(). Components never
 * call obj.connect()/GLib.timeout_add() directly; they go through their
 * Scope so disable() can never leak a handler that later fires on a
 * destroyed actor (a classic source of "extension broke after a while" bugs).
 */

import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';

import {guard, quietly} from './guard.ts';
import {log} from './log.ts';

export interface Connectable {
    connect(signal: string, callback: (...args: any[]) => any): number;
    disconnect(id: number): void;
}

export class Scope {
    readonly name: string;
    private disposers: (() => void)[] = [];
    private sources = new Set<number>();
    private laters = new Set<number>();
    private dead = false;

    constructor(name: string) {
        this.name = name;
    }

    get destroyed(): boolean {
        return this.dead;
    }

    /** Register a cleanup callback (runs on destroy, or now if already destroyed). */
    add(dispose: () => void): void {
        if (this.dead) {
            quietly(dispose);
            return;
        }
        this.disposers.push(dispose);
    }

    /**
     * Connect a guarded handler. `fallback` is returned when the handler
     * throws (use false = Clutter.EVENT_PROPAGATE for event signals).
     */
    connect(target: Connectable, signal: string, handler: (...args: any[]) => any,
        fallback?: unknown): number {
        if (this.dead)
            return 0;
        const id = target.connect(signal, guard(`${this.name} ${signal}`, handler, fallback));
        let alive = true;
        let destroyId = 0;
        const dispose = () => {
            if (!alive)
                return;
            alive = false;
            quietly(() => target.disconnect(id));
            if (destroyId)
                quietly(() => target.disconnect(destroyId));
        };
        this.add(dispose);
        // A destroyed actor drops its handlers itself; touching it afterwards
        // only produces "already disposed" criticals, so forget the handle.
        if (target instanceof Clutter.Actor && signal !== 'destroy') {
            destroyId = target.connect('destroy', () => {
                alive = false;
                this.forget(dispose);
            });
        }
        return id;
    }

    /**
     * Destroy `actor` with this scope. If something else destroys it first
     * (e.g. the shell tearing down uiGroup on shutdown), the scope forgets
     * it instead of touching a disposed object.
     */
    own<T extends Clutter.Actor>(actor: T): T {
        let alive = true;
        const dispose = () => {
            if (!alive)
                return;
            alive = false;
            quietly(() => actor.disconnect(destroyId));
            quietly(() => actor.destroy());
        };
        const destroyId = actor.connect('destroy', () => {
            alive = false;
            this.forget(dispose);
        });
        this.add(dispose);
        return actor;
    }

    /** setTimeout-like; return true from `fn` to keep repeating. */
    timeout(ms: number, label: string, fn: () => boolean | void): number {
        if (this.dead)
            return 0;
        let id = 0;
        const run = guard(`${this.name} timeout ${label}`, fn, false);
        id = GLib.timeout_add(GLib.PRIORITY_DEFAULT, Math.max(0, Math.round(ms)), () => {
            const again = run() === true && !this.dead;
            if (!again)
                this.sources.delete(id);
            return again ? GLib.SOURCE_CONTINUE : GLib.SOURCE_REMOVE;
        });
        GLib.Source.set_name_by_id(id, `[fathom] ${this.name} ${label}`);
        this.sources.add(id);
        return id;
    }

    idle(label: string, fn: () => void): number {
        if (this.dead)
            return 0;
        let id = 0;
        const run = guard(`${this.name} idle ${label}`, fn);
        id = GLib.idle_add(GLib.PRIORITY_DEFAULT_IDLE, () => {
            this.sources.delete(id);
            run();
            return GLib.SOURCE_REMOVE;
        });
        GLib.Source.set_name_by_id(id, `[fathom] ${this.name} ${label}`);
        this.sources.add(id);
        return id;
    }

    /** Remove a pending timeout/idle created by this scope. Returns 0 for easy reset. */
    clear(id: number): 0 {
        if (id && this.sources.delete(id))
            GLib.source_remove(id);
        return 0;
    }

    /** Run `fn` right before the next redraw (after layout), once. */
    beforeRedraw(label: string, fn: () => void): number {
        if (this.dead)
            return 0;
        const laters = global.compositor.get_laters();
        let id = 0;
        const run = guard(`${this.name} later ${label}`, fn);
        id = laters.add(Meta.LaterType.BEFORE_REDRAW, () => {
            this.laters.delete(id);
            run();
            return GLib.SOURCE_REMOVE;
        });
        this.laters.add(id);
        return id;
    }

    clearLater(id: number): 0 {
        if (id && this.laters.delete(id))
            quietly(() => global.compositor.get_laters().remove(id));
        return 0;
    }

    /**
     * Create a child scope destroyed together with this one. A child that
     * is destroyed first unregisters itself, so short-lived children (one
     * per window, per dock item) do not accumulate in long sessions.
     */
    child(name: string): Scope {
        const scope = new Scope(`${this.name}/${name}`);
        const dispose = () => scope.destroy();
        this.add(dispose);
        scope.add(() => this.forget(dispose));
        return scope;
    }

    private forget(dispose: () => void): void {
        if (this.dead)
            return;
        const index = this.disposers.indexOf(dispose);
        if (index >= 0)
            this.disposers.splice(index, 1);
    }

    destroy(): void {
        if (this.dead)
            return;
        this.dead = true;
        for (const id of this.sources)
            quietly(() => GLib.source_remove(id));
        this.sources.clear();
        const laters = this.laters.size ? global.compositor.get_laters() : null;
        for (const id of this.laters)
            quietly(() => laters?.remove(id));
        this.laters.clear();
        const disposers = this.disposers.reverse();
        this.disposers = [];
        for (const dispose of disposers) {
            try {
                dispose();
            } catch (e) {
                // Logged but not reported: a teardown error must not trigger a rebuild.
                log.error(`${this.name} dispose`, e);
            }
        }
    }
}
