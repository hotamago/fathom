import assert from 'node:assert/strict';
import test from 'node:test';

import {Backoff, RateLimiter} from '../src/lib/resilience.ts';

test('backoff doubles up to 30 s and starts over after a success', () => {
    const backoff = new Backoff();
    const delays = Array.from({length: 9}, () => backoff.next());
    assert.deepEqual(delays, [500, 1000, 2000, 4000, 8000, 16000, 30000, 30000, 30000]);
    backoff.reset();
    assert.equal(backoff.next(), 500);
});

test('rate limiter drops repeats and counts them', () => {
    const limiter = new RateLimiter(1000);
    assert.equal(limiter.check('a', 0), 0);
    assert.equal(limiter.check('a', 10), -1);
    assert.equal(limiter.check('a', 20), -1);
    assert.equal(limiter.check('b', 20), 0);
    assert.equal(limiter.check('a', 1000), 2);
});
