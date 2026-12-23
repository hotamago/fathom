import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

import {guard} from '../core/guard.ts';
import {log, nowMs} from '../core/log.ts';
import type {Scope} from '../core/scope.ts';
import {Catalog, type MetricRow} from '../lib/metrics.ts';
import {Backoff} from '../lib/resilience.ts';

const NAME = 'io.github.hotamago.Fathom';
const PATH = '/io/github/hotamago/Fathom';
const IFACE = 'io.github.hotamago.Fathom1';

/** `missing`: not installed. `stalled`: it runs but does not answer. */
export type Link = 'connecting' | 'ready' | 'missing' | 'stalled';
type Trouble = 'missing' | 'stalled' | 'cancelled' | 'failed';

export class ServiceError extends Error {
    readonly reason: Trouble;

    constructor(reason: Trouble, message: string) {
        super(message);
        this.name = 'ServiceError';
        this.reason = reason;
    }
}

export interface Wish {ids: string[]; intervalMs: number}

export interface Handlers {
    catalog(catalog: Catalog): void;
    /** New values, in the order of the ids asked for. */
    frame(ids: readonly string[], values: readonly number[]): void;
    link(state: Link): void;
}

/**
 * The only place that talks to the service. Every call is asynchronous and has a timeout, so a dead or stuck service
 * never blocks the shell. D-Bus starts the service on the first call, systemd restarts it when it crashes or hangs.
 *
 * Says what it wants with {@link want}; the rest (starting, asking again after a restart, noticing that frames stop
 * coming) happens here.
 */
export class ServiceClient {
    link: Link = 'connecting';
    catalog: Catalog | null = null;
    private readonly scope: Scope;
    private readonly handlers: Handlers;
    private readonly cancellable = new Gio.Cancellable();
    private readonly backoff = new Backoff();
    private wish: Wish | null = null;
    /** What the service sends now: the subscription with this serial. */
    private active: Wish | null = null;
    private serial = 0;
    /** The subscription being made. Its first frame may come before the reply. */
    private asking: Wish | null = null;
    private busy = false;
    private again = false;
    private retryId = 0;
    private watchdogId = 0;
    private lastFrame = 0;
    private owner = '';

    constructor(parent: Scope, handlers: Handlers) {
        this.scope = parent.child('service');
        this.handlers = handlers;
        const bus = Gio.DBus.session;
        const signalId = bus.signal_subscribe(NAME, IFACE, null, PATH, null, Gio.DBusSignalFlags.NONE,
            guard('service signal', (_c: unknown, _s: unknown, _p: unknown, _i: unknown, name: string, params: GLib.Variant) =>
                this.received(name, params)));
        this.scope.add(() => bus.signal_unsubscribe(signalId));
        const watchId = Gio.bus_watch_name(Gio.BusType.SESSION, NAME, Gio.BusNameWatcherFlags.NONE,
            (_c, _n, owner) => this.appeared(owner), () => this.vanished());
        this.scope.add(() => Gio.bus_unwatch_name(watchId));
        this.scope.add(() => this.cancellable.cancel());
        // The service keeps a subscription until its caller leaves the bus, and the shell stays.
        this.scope.add(() => this.dismiss());
    }

    // ----- asking ---------------------------------------------------------------

    /** Get these metrics at this pace from now on; `null` stops everything. */
    want(wish: Wish | null): void {
        const same = wish && this.wish && wish.intervalMs === this.wish.intervalMs
            && wish.ids.length === this.wish.ids.length && wish.ids.every((id, i) => id === this.wish!.ids[i]);
        if (same || (!wish && !this.wish))
            return;
        this.wish = wish;
        if (wish) {
            this.sync();
        } else {
            this.retryId = this.scope.clear(this.retryId);
            this.watchdogId = this.scope.clear(this.watchdogId);
            this.dismiss();
        }
    }

    /** Try again now instead of waiting for the next attempt. */
    retry(): void {
        if (this.wish && this.link !== 'ready') {
            this.backoff.reset();
            this.sync();
        }
    }

    private dismiss(): void {
        if (!this.active && !this.asking)
            return;
        this.active = null;
        // Without a reply, and never starting a service that is gone.
        Gio.DBus.session.call(NAME, PATH, IFACE, 'Unsubscribe', null, null, Gio.DBusCallFlags.NO_AUTO_START, 1000, null, null);
    }

    /** Bring the service in line with the wish. One conversation at a time, so frames cannot be mixed up. */
    private sync(): void {
        this.retryId = this.scope.clear(this.retryId);
        if (this.busy) {
            this.again = true;
            return;
        }
        this.busy = true;
        this.subscribe().then(() => {
            this.assertAlive();
            this.backoff.reset();
            this.setLink('ready');
        }).catch((e: unknown) => {
            if (this.scope.destroyed)
                return;
            log.error('service', e);
            this.failed(e instanceof ServiceError && e.reason === 'missing' ? 'missing' : 'stalled');
        }).finally(() => {
            this.busy = false;
            this.asking = null;
            if (this.scope.destroyed)
                return;
            if (!this.wish)
                this.dismiss();
            else if (this.again)
                this.sync();
            this.again = false;
        });
    }

    private async subscribe(): Promise<void> {
        if (!this.catalog)
            await this.readCatalog();
        const {wish} = this;
        if (!wish)
            return;
        this.asking = wish;
        const reply = await this.call('Subscribe', new GLib.Variant('(asu)', [wish.ids, wish.intervalMs]), '(u)', 8000);
        this.assertAlive();
        this.serial = reply.get_child_value(0).get_uint32();
        this.active = wish;
        this.lastFrame = nowMs();
        this.watch(wish.intervalMs);
    }

    private async readCatalog(): Promise<void> {
        const reply = await this.call('GetCatalog', null, '(ua(ssssssddd)a{ss})', 8000);
        this.assertAlive();
        const [generation, rows, info] = reply.deepUnpack() as [number, MetricRow[], Record<string, string>];
        this.catalog = new Catalog(generation, rows, info);
        this.handlers.catalog(this.catalog);
    }

    /** Values of the last minutes, oldest first. */
    async history(ids: string[], stepMs: number, count: number): Promise<Record<string, number[]>> {
        const reply = await this.call('GetHistory', new GLib.Variant('(asuu)', [ids, stepMs, count]), '(a{sad})');
        return (reply.deepUnpack() as [Record<string, number[]>])[0];
    }

    // ----- hearing --------------------------------------------------------------

    private received(name: string, params: GLib.Variant): void {
        if (name === 'CatalogChanged') {
            if (params.get_child_value(0).get_uint32() !== this.catalog?.generation)
                this.readCatalog().catch((e: unknown) => log.error('catalog', e));
            return;
        }
        if (name !== 'Frame')
            return;
        const serial = params.get_child_value(0).get_uint32();
        const of = this.asking && serial !== this.serial ? this.asking : this.active;
        if (!of || (of === this.active && serial !== this.serial))
            return;
        const values = params.get_child_value(1).deepUnpack() as number[];
        if (values.length !== of.ids.length)
            return;
        this.lastFrame = nowMs();
        this.handlers.frame(of.ids, values);
    }

    /** Frames that stop coming are the only sign of a service that hangs. */
    private watch(intervalMs: number): void {
        this.scope.clear(this.watchdogId);
        const patience = Math.max(6000, intervalMs * 3);
        this.watchdogId = this.scope.timeout(patience, 'watchdog', () => {
            if (nowMs() - this.lastFrame < patience)
                return true;
            this.watchdogId = 0;
            log.warn('no values for', Math.round(patience / 1000), 's, asking again');
            this.failed('stalled');
            return false;
        });
    }

    // ----- trouble --------------------------------------------------------------

    private failed(link: Link): void {
        this.watchdogId = this.scope.clear(this.watchdogId);
        this.active = null;
        this.setLink(link);
        this.later(this.backoff.next());
    }

    private later(ms: number): void {
        if (!this.wish)
            return;
        this.scope.clear(this.retryId);
        this.retryId = this.scope.timeout(ms, 'reconnect', () => {
            this.retryId = 0;
            this.sync();
        });
    }

    private setLink(link: Link): void {
        if (this.link === link)
            return;
        this.link = link;
        this.handlers.link(link);
    }

    private appeared(owner: string): void {
        if (this.owner === owner)
            return;
        const restarted = this.owner !== '';
        this.owner = owner;
        if (restarted) {
            // Another process, maybe another version: nothing it said before counts.
            this.catalog = null;
            this.active = null;
            if (this.wish)
                this.sync();
        }
    }

    private vanished(): void {
        if (!this.owner)
            return;
        this.owner = '-';
        this.catalog = null;
        this.active = null;
        this.watchdogId = this.scope.clear(this.watchdogId);
        // It leaves on its own when nobody listens. Otherwise give systemd the chance to restart it first.
        if (this.wish) {
            this.setLink('connecting');
            this.later(1500);
        }
    }

    /** After an `await`: the extension may have been switched off while the reply was on its way. */
    private assertAlive(): void {
        if (this.scope.destroyed)
            throw new ServiceError('cancelled', 'switched off');
    }

    private async call(method: string, args: GLib.Variant | null, reply: string | null, timeout = 4000): Promise<GLib.Variant> {
        const bus = Gio.DBus.session;
        return new Promise((resolve, reject) => {
            bus.call(NAME, PATH, IFACE, method, args, reply ? new GLib.VariantType(reply) : null, Gio.DBusCallFlags.NONE,
                timeout, this.cancellable, (_bus, result) => {
                    try {
                        resolve(bus.call_finish(result));
                    } catch (e) {
                        reject(explain(method, e));
                    }
                });
        });
    }
}

function explain(method: string, error: unknown): ServiceError {
    const e = error as GLib.Error;
    const message = `${method}: ${e.message}`;
    const is = (...codes: number[]) => codes.some(code => e.matches?.(Gio.dbus_error_quark(), code) ?? false);
    if (e.matches?.(Gio.io_error_quark(), Gio.IOErrorEnum.CANCELLED))
        return new ServiceError('cancelled', message);
    if (is(Gio.DBusError.SERVICE_UNKNOWN, Gio.DBusError.SPAWN_EXEC_FAILED, Gio.DBusError.SPAWN_SERVICE_NOT_FOUND))
        return new ServiceError('missing', message);
    if (e.matches?.(Gio.io_error_quark(), Gio.IOErrorEnum.TIMED_OUT) || is(Gio.DBusError.NO_REPLY, Gio.DBusError.TIMEOUT))
        return new ServiceError('stalled', message);
    return new ServiceError('failed', message);
}
