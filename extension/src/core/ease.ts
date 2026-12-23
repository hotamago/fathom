import type Clutter from 'gi://Clutter';

/**
 * Typed wrapper for GNOME Shell's Clutter.Actor.ease().
 *
 * IMPORTANT: property names MUST be snake_case (translation_x, scale_y).
 * ease() looks transitions up by the hyphenated GObject name derived from
 * the key ('_' -> '-'); a camelCase key (translationX, which the @girs
 * typings suggest) still animates but no transition is found, so
 * onStopped/onComplete fire immediately instead of at the end.
 */
export interface EaseParams {
    duration?: number;
    delay?: number;
    mode?: Clutter.AnimationMode;
    onStopped?: (finished: boolean) => void;
    onComplete?: () => void;
    [snakeCaseProperty: string]: unknown;
}

export function ease(actor: Clutter.Actor, params: EaseParams): void {
    for (const key of Object.keys(params)) {
        if (/[A-Z]/.test(key) && !['onStopped', 'onComplete'].includes(key))
            throw new Error(`ease(): use snake_case property names, got "${key}"`);
    }
    (actor as unknown as {ease(p: EaseParams): void}).ease(params);
}
