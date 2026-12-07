import assert from 'node:assert/strict';
import test from 'node:test';
import { ApiError } from './api-error.ts';
import { BusClient, type BusDelivery, type BusSeams, type BusSocket } from './bus.ts';
import { encodeSample } from './bus-frame.ts';

/** A manual clock: timers fire only when the test advances it, in due order. */
class Clock {
  now = 0;
  private nextId = 1;
  private timers = new Map<number, { at: number; cb: () => void }>();
  timer = (cb: () => void, ms: number): unknown => {
    const id = this.nextId;
    this.nextId += 1;
    this.timers.set(id, { at: this.now + ms, cb });
    return id;
  };
  cancel = (handle: unknown): void => {
    this.timers.delete(handle as number);
  };
  advance(ms: number): void {
    const end = this.now + ms;
    for (;;) {
      let due: { id: number; at: number; cb: () => void } | null = null;
      for (const [id, timer] of this.timers) {
        if (timer.at <= end && (due === null || timer.at < due.at || (timer.at === due.at && id < due.id))) due = { id, at: timer.at, cb: timer.cb };
      }
      if (due === null) break;
      this.timers.delete(due.id);
      this.now = due.at;
      due.cb();
    }
    this.now = end;
  }
}

/** The fake WebSocket: the test opens it, delivers frames, or drops it without a close. */
class FakeSocket implements BusSocket {
  sent: string[] = [];
  closeCount = 0;
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  onmessage: ((data: string | Uint8Array) => void) | null = null;
  send(data: string): void {
    this.sent.push(data);
  }
  close(): void {
    this.closeCount += 1;
    this.onclose?.();
  }
  open(): void {
    this.onopen?.();
  }
  message(data: string | Uint8Array): void {
    this.onmessage?.(data);
  }
  /** An unexpected close (the network dropped): no close() call, just the event. */
  drop(): void {
    this.onclose?.();
  }
  ops(): { t: string; id?: string; topics?: string[]; machine?: string }[] {
    return this.sent.map((text) => JSON.parse(text) as { t: string });
  }
}

/** Let the promise chains (authorize, then/catch) run: the seams answer synchronously-resolved promises. */
async function flush(): Promise<void> {
  for (let i = 0; i < 6; i += 1) await Promise.resolve();
}

function rig() {
  const clock = new Clock();
  const sockets: FakeSocket[] = [];
  const visibilityCbs: ((hidden: boolean) => void)[] = [];
  const pageShowCbs: (() => void)[] = [];
  let hidden = false;
  let authorizeImpl: () => Promise<void> = async () => {};
  let authorizeCalls = 0;
  const seams: BusSeams = {
    connect() {
      const socket = new FakeSocket();
      sockets.push(socket);
      return socket;
    },
    hidden: () => hidden,
    onVisibility(cb) {
      visibilityCbs.push(cb);
      return () => {
        const at = visibilityCbs.indexOf(cb);
        if (at >= 0) visibilityCbs.splice(at, 1);
      };
    },
    onPageShow(cb) {
      pageShowCbs.push(cb);
      return () => {};
    },
    timer: clock.timer,
    cancelTimer: clock.cancel,
    authorize: () => {
      authorizeCalls += 1;
      return authorizeImpl();
    },
    random: () => 0.5,
  };
  const client = new BusClient(seams);
  const deliveries: BusDelivery[] = [];
  const states: string[] = [];
  client.onState((state) => states.push(state));
  return {
    client, clock, sockets, deliveries, states,
    listen: (topics: ('presence' | 'traffic' | 'activity')[], machine = 'all') => client.subscribe(topics, machine, (d) => deliveries.push(d)),
    last: (): FakeSocket => sockets[sockets.length - 1],
    setHidden(value: boolean) {
      hidden = value;
      for (const cb of [...visibilityCbs]) cb(value);
    },
    pageShow() {
      for (const cb of [...pageShowCbs]) cb();
    },
    setAuthorize(fn: () => Promise<void>) {
      authorizeImpl = fn;
    },
    authorizeCalls: () => authorizeCalls,
  };
}

/** Answer one pending subscribe op by its correlation id (the ack the Hub sends). */
function ack(socket: FakeSocket, id: string, topics: string[], slots: Record<string, number> = {}): void {
  socket.message(JSON.stringify({ t: 'subscribed', id, topics, slots }));
}

const ROW = { id: 'dsh-m1', name: 'M1', online: true, enter: '/api/v0/machines/dsh-m1/enter', pending: false, matchCode: null, joinId: null, expiresAtMs: null, expired: false };

test('lazy connect: no socket until the first subscribe; the uplink is the t-form op', () => {
  const r = rig();
  assert.equal(r.sockets.length, 0);
  assert.equal(r.client.getState(), 'idle');
  const off = r.listen(['presence']);
  assert.equal(r.sockets.length, 1);
  assert.equal(r.client.getState(), 'connecting');
  assert.deepEqual(r.last().ops(), [], 'nothing is sent before the socket opens');
  r.last().open();
  assert.equal(r.client.getState(), 'live');
  assert.deepEqual(r.last().ops(), [{ t: 'subscribe', id: 's1', topics: ['presence'] }]);
  ack(r.last(), 's1', ['presence']);
  assert.deepEqual(r.deliveries, [{ kind: 'subscribed', topics: ['presence'], slots: {} }]);
  off();
  r.client.dispose();
});

test('snapshot markers, rows and deltas reach the subscriber; binary samples decode', () => {
  const r = rig();
  r.listen(['presence', 'traffic']);
  const socket = r.last();
  socket.open();
  assert.equal(socket.ops().length, 2, 'one op per (topic, machine) key');
  ack(socket, 's1', ['presence']);
  ack(socket, 's2', ['traffic'], { 'dsh-m1': 1 });
  socket.message(JSON.stringify({ t: 'snapshot.begin', topic: 'presence' }));
  socket.message(JSON.stringify({ t: 'machine.row', row: ROW }));
  socket.message(JSON.stringify({ t: 'snapshot.end', topic: 'presence' }));
  socket.message(JSON.stringify({ t: 'machine.online', machineId: 'dsh-m1', name: 'M1', at: 10, seq: 1 }));
  const chunk = new Uint8Array(52);
  chunk.set(encodeSample(0, 0, 1000, [10, 20, 30, 40]), 0);
  chunk.set(encodeSample(1, 1, 1000, [1, 2, 3, 4]), 26);
  socket.message(chunk);
  assert.deepEqual(r.deliveries.map((d) => d.kind), ['subscribed', 'subscribed', 'snapshot-begin', 'event', 'snapshot-end', 'event', 'samples']);
  const row = r.deliveries[3];
  assert.equal(row.kind === 'event' && row.event.t === 'machine.row' ? row.event.row.id : null, 'dsh-m1');
  const samples = r.deliveries[6];
  assert.deepEqual(samples.kind === 'samples' ? samples.samples : null, [
    { kind: 0, slot: 0, ts: 1000, wireIn: 10, wireOut: 20, tunnelIn: 30, tunnelOut: 40 },
    { kind: 1, slot: 1, ts: 1000, wireIn: 1, wireOut: 2, tunnelIn: 3, tunnelOut: 4 },
  ]);
  const trafficAck = r.deliveries[1];
  assert.deepEqual(trafficAck.kind === 'subscribed' ? trafficAck.slots : null, { 'dsh-m1': 1 });
  r.client.dispose();
});

test('the machine filter rides the op lowercased and filters deliveries', () => {
  const r = rig();
  r.listen(['presence'], 'DSH-M1');
  const socket = r.last();
  socket.open();
  assert.deepEqual(socket.ops()[0], { t: 'subscribe', id: 's1', topics: ['presence'], machine: 'dsh-m1' });
  ack(socket, 's1', ['presence']);
  socket.message(JSON.stringify({ t: 'machine.online', machineId: 'dsh-m2', at: 1, seq: 1 }));
  socket.message(JSON.stringify({ t: 'machine.row', row: { ...ROW, id: 'dsh-m2' } }));
  assert.deepEqual(r.deliveries.map((d) => d.kind), ['subscribed'], 'the other machine does not reach this key');
  socket.message(JSON.stringify({ t: 'machine.online', machineId: 'DSH-M1', at: 2, seq: 2 }));
  assert.equal(r.deliveries.length, 2);
  r.client.dispose();
});

test('grace-close ~5 s after the last unsubscribe; a new subscriber within the grace keeps the socket', () => {
  const r = rig();
  const off = r.listen(['presence']);
  const socket = r.last();
  socket.open();
  ack(socket, 's1', ['presence']);
  off();
  assert.equal(socket.ops().filter((o) => o.t === 'unsubscribe').length, 1);
  assert.equal(socket.closeCount, 0, 'not yet: the grace runs');
  r.clock.advance(4999);
  assert.equal(socket.closeCount, 0);
  r.clock.advance(1);
  assert.equal(socket.closeCount, 1);
  assert.equal(r.client.getState(), 'idle');
  // Again, but a new subscriber arrives within the grace: the same socket stays.
  const off2 = r.listen(['presence']);
  r.last().open();
  ack(r.last(), 's2', ['presence']);
  off2();
  r.clock.advance(3000);
  const off3 = r.listen(['presence']);
  r.clock.advance(10000);
  assert.equal(r.last().closeCount, 0, 'the grace was cancelled');
  assert.equal(r.client.getState(), 'live');
  assert.equal(r.last().ops().filter((o) => o.t === 'subscribe').length, 2, 'the new key subscribed on the open socket');
  off3();
  r.client.dispose();
});

test('two listeners share one key; the unsubscribe op goes only on the last', () => {
  const r = rig();
  const got1: BusDelivery[] = [];
  const got2: BusDelivery[] = [];
  const off1 = r.client.subscribe(['presence'], 'all', (d) => got1.push(d));
  const off2 = r.client.subscribe(['presence'], 'all', (d) => got2.push(d));
  const socket = r.last();
  socket.open();
  assert.equal(socket.ops().length, 1, 'one server subscription for the shared key');
  ack(socket, 's1', ['presence']);
  assert.equal(got1.length, 1);
  assert.equal(got2.length, 1);
  off1();
  assert.equal(socket.ops().filter((o) => o.t === 'unsubscribe').length, 0);
  socket.message(JSON.stringify({ t: 'machine.online', machineId: 'dsh-m1', at: 1, seq: 1 }));
  assert.equal(got1.length, 1, 'the gone listener hears nothing');
  assert.equal(got2.length, 2);
  off2();
  assert.equal(socket.ops().filter((o) => o.t === 'unsubscribe').length, 1);
  r.client.dispose();
});

test('hidden closes the socket with zero traffic; visible reopens and re-subscribes', () => {
  const r = rig();
  r.listen(['presence']);
  const socket = r.last();
  socket.open();
  ack(socket, 's1', ['presence']);
  r.setHidden(true);
  assert.equal(socket.closeCount, 1);
  assert.equal(r.client.getState(), 'paused');
  r.clock.advance(120000);
  assert.equal(r.sockets.length, 1, 'no reconnect while hidden');
  r.setHidden(false);
  assert.equal(r.sockets.length, 2);
  assert.equal(r.client.getState(), 'connecting');
  r.last().open();
  assert.equal(r.client.getState(), 'live');
  assert.equal(r.last().ops().filter((o) => o.t === 'subscribe').length, 1, 'the reopen re-subscribes (a fresh snapshot)');
  r.client.dispose();
});

test('a subscriber while hidden does not connect; the visible tab connects it', () => {
  const r = rig();
  r.setHidden(true);
  r.listen(['traffic']);
  assert.equal(r.sockets.length, 0, 'hidden = zero bytes');
  r.setHidden(false);
  assert.equal(r.sockets.length, 1);
  r.client.dispose();
});

test('a persisted pageshow reopens and resyncs even when the state still says live', () => {
  const r = rig();
  r.listen(['presence']);
  const socket = r.last();
  socket.open();
  ack(socket, 's1', ['presence']);
  assert.equal(r.client.getState(), 'live');
  r.pageShow();
  assert.equal(socket.closeCount, 1, 'the frozen socket is closed');
  assert.equal(r.sockets.length, 2);
  r.last().open();
  assert.equal(r.last().ops().filter((o) => o.t === 'subscribe').length, 1);
  r.client.dispose();
});

test('an unexpected close reconnects with capped backoff; authorize runs before each attempt', async () => {
  const r = rig();
  r.listen(['presence']);
  r.last().open();
  ack(r.last(), 's1', ['presence']);
  r.last().drop();
  assert.equal(r.client.getState(), 'reconnecting');
  assert.equal(r.sockets.length, 1);
  r.clock.advance(999);
  await flush();
  assert.equal(r.sockets.length, 1, 'the backoff has not run out');
  r.clock.advance(1);
  await flush();
  assert.equal(r.authorizeCalls(), 1);
  assert.equal(r.sockets.length, 2);
  r.last().open();
  assert.equal(r.client.getState(), 'live');
  // The attempt counter reset on open: the next drop waits one second again.
  r.last().drop();
  r.clock.advance(1000);
  await flush();
  assert.equal(r.sockets.length, 3);
  // Without an open, the delay doubles up to the 30 s cap (rand 0.5 = the raw delay).
  const delays = [2000, 4000, 8000, 16000, 30000, 30000];
  for (const delay of delays) {
    r.last().drop();
    const before = r.sockets.length;
    r.clock.advance(delay - 1);
    await flush();
    assert.equal(r.sockets.length, before, 'still waiting');
    r.clock.advance(1);
    await flush();
    assert.equal(r.sockets.length, before + 1, 'the capped backoff fired');
  }
  r.client.dispose();
});

test('a 401/403 authorize refusal is terminal: stop, notify, return to login', async () => {
  for (const status of [401, 403]) {
    const r = rig();
    r.listen(['presence']);
    r.last().open();
    ack(r.last(), 's1', ['presence']);
    r.last().drop();
    r.setAuthorize(async () => {
      throw new ApiError(status, status === 401 ? 'unauthorized' : 'second_factor_required', 'gone', null);
    });
    r.clock.advance(1000);
    await flush();
    assert.equal(r.client.getState(), 'closed-auth');
    assert.ok(r.states.includes('closed-auth'));
    r.clock.advance(300000);
    await flush();
    assert.equal(r.sockets.length, 1, 'no reconnect loop after a terminal refusal');
    r.listen(['traffic']);
    assert.equal(r.sockets.length, 1, 'a new subscriber does not retry a terminal client');
    r.client.reset();
    assert.equal(r.client.getState(), 'idle');
    r.listen(['presence']);
    assert.equal(r.sockets.length, 2, 'reset (a new sign-in) connects again');
    r.client.dispose();
  }
});

test('a resync re-subscribes the affected keys and re-authorizes; a seq gap triggers it too', async () => {
  const r = rig();
  r.listen(['presence']);
  const socket = r.last();
  socket.open();
  ack(socket, 's1', ['presence']);
  socket.message(JSON.stringify({ t: 'resync', topics: ['presence'] }));
  await flush();
  assert.ok(r.deliveries.some((d) => d.kind === 'resync'));
  assert.equal(socket.ops().filter((o) => o.t === 'subscribe').length, 2, 'the key re-subscribed for a fresh snapshot');
  assert.equal(r.authorizeCalls(), 1);
  // A sequence gap the server did not signal: the client resyncs itself.
  socket.message(JSON.stringify({ t: 'machine.online', machineId: 'dsh-m1', at: 1, seq: 1 }));
  socket.message(JSON.stringify({ t: 'machine.online', machineId: 'dsh-m1', at: 3, seq: 3 }));
  await flush();
  assert.equal(r.deliveries.filter((d) => d.kind === 'resync').length, 2);
  assert.equal(socket.ops().filter((o) => o.t === 'subscribe').length, 3);
  // A resync whose re-auth refuses 403 is terminal.
  r.setAuthorize(async () => {
    throw new ApiError(403, 'second_factor_required', 'gone', null);
  });
  socket.message(JSON.stringify({ t: 'resync', topics: ['presence'] }));
  await flush();
  assert.equal(r.client.getState(), 'closed-auth');
  r.client.dispose();
});

test('an error envelope with the subscribe id reaches that subscriber with its code', () => {
  const r = rig();
  r.listen(['presence'], 'dsh-foreign');
  const socket = r.last();
  socket.open();
  socket.message(JSON.stringify({ t: 'error', id: 's1', code: 'machine_not_allowed', message: 'not the own machine' }));
  const error = r.deliveries.find((d) => d.kind === 'error');
  assert.ok(error && error.kind === 'error');
  assert.equal(error.code, 'machine_not_allowed');
  r.client.dispose();
});

test('a quick unsubscribe before the ack still tells the server (no orphan subscription)', () => {
  const r = rig();
  const off = r.listen(['presence']);
  const socket = r.last();
  socket.open();
  assert.equal(socket.ops().filter((o) => o.t === 'subscribe').length, 1);
  off();
  assert.equal(socket.ops().filter((o) => o.t === 'unsubscribe').length, 1, 'the pending key is unsubscribed');
  r.clock.advance(5000);
  assert.equal(socket.closeCount, 1, 'the grace still closes the idle socket');
  r.client.dispose();
});

test('unknown or malformed frames are dropped without a throw', () => {
  const r = rig();
  r.listen(['presence']);
  const socket = r.last();
  socket.open();
  ack(socket, 's1', ['presence']);
  const before = r.deliveries.length;
  for (const bad of ['not json', '{"t":"wat"}', '{"t":"machine.online"}', '{"t":"machine.online","machineId":"dsh-m1"}']) {
    socket.message(bad);
  }
  socket.message(new Uint8Array(5));
  assert.equal(r.deliveries.length, before);
  assert.equal(r.client.getState(), 'live');
  r.client.dispose();
});
