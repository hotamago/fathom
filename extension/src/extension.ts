/**
 * Fathom: entry point loaded by GNOME Shell.
 *
 * Keep this file tiny: all work happens in Runtime so that enable() and
 * disable() are trivially correct and symmetric. disable() must always
 * leave the shell exactly as it was (GNOME also calls it on lock screen).
 */

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

import {log} from './core/log.ts';
import {Scope} from './core/scope.ts';
import {Runtime} from './runtime.ts';

export default class FathomExtension extends Extension {
    /** Owns everything Runtime creates, also when its constructor fails half way. */
    private scope: Scope | null = null;
    runtime: Runtime | null = null;

    override enable(): void {
        try {
            this.scope = new Scope('runtime');
            this.runtime = new Runtime(this, this.scope);
        } catch (e) {
            log.error('enable', e);
            this.disable();
            throw e;
        }
    }

    override disable(): void {
        const {scope} = this;
        this.scope = null;
        this.runtime = null;
        scope?.destroy();
    }
}
