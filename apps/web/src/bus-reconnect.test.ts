import assert from 'node:assert/strict';
import test from 'node:test';
import { BACKOFF_CAP_MS, GRACE_MS, backoffDelay, transition } from './bus-reconnect.ts';

test('the backoff grows from one second, caps at 30 s, and jitters within +/-25%', () => {
  assert.equal(GRACE_MS, 5000);
  const mid = () => 0.5;
  assert.deepEqual([0, 1, 2, 3, 4].map((a) => backoffDelay(a, mid)), [1000, 2000, 4000, 8000, 16000]);
  assert.equal(backoffDelay(5, mid), 30000, '32 s raw is capped');
  assert.equal(backoffDelay(50, mid), BACKOFF_CAP_MS);
  // The jitter bounds: rand 0 -> 75% of raw, rand 1 -> 125% (still under the cap).
  assert.equal(backoffDelay(0, () => 0), 750);
  assert.equal(backoffDelay(0, () => 1), 1250);
  assert.equal(backoffDelay(9, () => 1), BACKOFF_CAP_MS);
  assert.ok(backoffDelay(9, () => 0) >= 22500);
});

test('the connection moves idle -> connecting -> live -> reconnecting -> connecting', () => {
  assert.equal(transition('idle', 'subscribe'), 'connecting');
  assert.equal(transition('connecting', 'open'), 'live');
  assert.equal(transition('live', 'close'), 'reconnecting');
  assert.equal(transition('connecting', 'close'), 'reconnecting');
  assert.equal(transition('reconnecting', 'retry'), 'connecting');
  assert.equal(transition('reconnecting', 'close'), 'reconnecting', 'a close while waiting changes nothing');
});

test('hidden pauses from every connected state; show wakes only a paused client', () => {
  for (const state of ['connecting', 'live', 'reconnecting'] as const) assert.equal(transition(state, 'hide'), 'paused');
  assert.equal(transition('paused', 'show'), 'connecting');
  assert.equal(transition('paused', 'subscribe'), 'paused', 'a hidden tab never connects');
  assert.equal(transition('idle', 'subscribe'), 'connecting');
  assert.equal(transition('live', 'show'), 'live', 'an open socket is left alone');
  assert.equal(transition('idle', 'hide'), 'idle');
});

test('the grace closes to idle; a stale open is ignored', () => {
  for (const state of ['live', 'connecting', 'reconnecting', 'paused'] as const) assert.equal(transition(state, 'grace'), 'idle');
  assert.equal(transition('idle', 'open'), 'idle');
  assert.equal(transition('live', 'subscribe'), 'live');
});

test('a 401/403 refusal is terminal: only reset leaves closed-auth', () => {
  for (const state of ['idle', 'connecting', 'live', 'reconnecting', 'paused'] as const) {
    assert.equal(transition(state, 'auth-refused'), 'closed-auth');
  }
  for (const signal of ['subscribe', 'open', 'close', 'show', 'retry', 'grace', 'hide', 'auth-refused'] as const) {
    assert.equal(transition('closed-auth', signal), 'closed-auth', signal);
  }
  assert.equal(transition('closed-auth', 'reset'), 'idle');
});
