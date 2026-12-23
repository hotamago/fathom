import type Gio from 'gi://Gio';

import type {FormatOptions} from '../lib/format.ts';
import {SETTINGS, sanitize, type Config, type SettingKey, type SettingValue} from '../lib/settingsSpec.ts';
import type {Scope} from './scope.ts';

/** Typed view over the extension's Gio.Settings; every value is checked by settingsSpec. */
export class Settings {
    readonly gsettings: Gio.Settings;

    constructor(gsettings: Gio.Settings) {
        this.gsettings = gsettings;
    }

    get<K extends SettingKey>(key: K): SettingValue<K> {
        const read = {
            b: () => this.gsettings.get_boolean(key),
            i: () => this.gsettings.get_int(key),
            s: () => this.gsettings.get_string(key),
            as: () => this.gsettings.get_strv(key),
        }[SETTINGS[key].type];
        return sanitize(key, read());
    }

    set<K extends SettingKey>(key: K, value: SettingValue<K>): void {
        const checked = sanitize(key, value);
        const write = {
            b: () => this.gsettings.set_boolean(key, checked as boolean),
            i: () => this.gsettings.set_int(key, checked as number),
            s: () => this.gsettings.set_string(key, checked as string),
            as: () => this.gsettings.set_strv(key, checked as string[]),
        }[SETTINGS[key].type];
        write();
    }

    apply(config: Partial<Config>): void {
        for (const [key, value] of Object.entries(config))
            this.set(key as SettingKey, value as never);
    }

    /** Whether the user, not the default, decided this value. */
    isChosen(key: SettingKey): boolean {
        return this.gsettings.get_user_value(key) !== null;
    }

    format(): FormatOptions {
        return {
            extraDigit: this.get('extra-digit'), temperatureUnit: this.get('temperature-unit'),
            networkUnit: this.get('network-unit'), sizeUnit: this.get('size-unit'),
        };
    }

    /** `callback` gets the keys changed in the same main loop iteration (dconf writes arrive in bursts). */
    watch(scope: Scope, callback: (keys: ReadonlySet<SettingKey>) => void): void {
        const pending = new Set<SettingKey>();
        let idleId = 0;
        scope.connect(this.gsettings, 'changed', (_s: Gio.Settings, key: string) => {
            if (!(key in SETTINGS))
                return;
            pending.add(key as SettingKey);
            idleId ||= scope.idle('settings', () => {
                idleId = 0;
                const keys = new Set(pending);
                pending.clear();
                callback(keys);
            });
        });
    }
}
