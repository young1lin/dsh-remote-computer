import assert from 'node:assert/strict';
import test from 'node:test';
import {
  PING_OP, SAMPLE_BYTES, decodeSamples, encodeSample, isTopic, parseEnvelope, subscribeOp, topicOfEnvelope, unsubscribeOp,
} from './bus-frame.ts';

// The Rust vector (bus.rs the_binary_sample_is_26_little_endian_bytes): kind 1, slot 7,
// ts 0x0102030405060708, rates 0x11121314 / 0x21222324 / 0x31323334 / 0x41424344.
const VECTOR = Uint8Array.from([
  1, 7,
  0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01,
  0x14, 0x13, 0x12, 0x11,
  0x24, 0x23, 0x22, 0x21,
  0x34, 0x33, 0x32, 0x31,
  0x44, 0x43, 0x42, 0x41,
]);

test('the binary sample is 26 little-endian bytes, both ways against the Rust vector', () => {
  // The Rust vector's ts is a full u64 beyond 2^53: encode takes a bigint; decode answers the
  // nearest Number (epoch milliseconds always fit the safe range).
  const ts = 0x0102030405060708n;
  const rates = [0x11121314, 0x21222324, 0x31323334, 0x41424344] as const;
  assert.deepEqual(encodeSample(1, 7, ts, rates), VECTOR);
  assert.equal(VECTOR.length, SAMPLE_BYTES);
  assert.deepEqual(decodeSamples(VECTOR), [{ kind: 1, slot: 7, ts: Number(ts), wireIn: rates[0], wireOut: rates[1], tunnelIn: rates[2], tunnelOut: rates[3] }]);
});

test('the aggregate is kind 0 slot 0; u32 rates saturate at 0xFFFFFFFF; ts is u64', () => {
  const bytes = encodeSample(0, 0, 1765000000000, [0, 0xffffffff, 5, 6]);
  assert.deepEqual(decodeSamples(bytes), [{ kind: 0, slot: 0, ts: 1765000000000, wireIn: 0, wireOut: 4294967295, tunnelIn: 5, tunnelOut: 6 }]);
});

test('a snapshot chunk decodes as concatenated records; a partial tail and an empty frame decode to nothing', () => {
  const a = encodeSample(0, 0, 1000, [1, 2, 3, 4]);
  const b = encodeSample(1, 1, 1000, [5, 6, 7, 8]);
  const c = encodeSample(1, 2, 1000, [9, 10, 11, 12]);
  const chunk = new Uint8Array(a.length + b.length + c.length);
  chunk.set(a, 0);
  chunk.set(b, a.length);
  chunk.set(c, a.length + b.length);
  const samples = decodeSamples(chunk);
  assert.equal(samples.length, 3);
  assert.deepEqual(samples.map((s) => s.slot), [0, 1, 2]);
  assert.deepEqual(samples[2], { kind: 1, slot: 2, ts: 1000, wireIn: 9, wireOut: 10, tunnelIn: 11, tunnelOut: 12 });
  const partial = new Uint8Array(a.length + 5);
  partial.set(a, 0);
  assert.equal(decodeSamples(partial).length, 1, 'the partial tail is ignored');
  assert.deepEqual(decodeSamples(new Uint8Array(0)), []);
  // A view into a larger buffer decodes by its own offset and length.
  const big = new Uint8Array(64);
  big.set(a, 10);
  assert.deepEqual(decodeSamples(big.subarray(10, 36)), decodeSamples(a));
});

test('the envelope parser accepts the wire kinds and drops everything else', () => {
  assert.deepEqual(parseEnvelope('{"t":"pong"}'), { t: 'pong' });
  assert.deepEqual(parseEnvelope('{"t":"subscribed","id":"s1","topics":["traffic"],"slots":{"dsh-m1":1}}'), { t: 'subscribed', id: 's1', topics: ['traffic'], slots: { 'dsh-m1': 1 } });
  assert.deepEqual(parseEnvelope('{"t":"snapshot.begin","topic":"presence"}'), { t: 'snapshot.begin', topic: 'presence' });
  assert.deepEqual(parseEnvelope('{"t":"resync","topics":["presence","traffic"]}'), { t: 'resync', topics: ['presence', 'traffic'] });
  assert.deepEqual(parseEnvelope('{"t":"error","id":"s1","code":"machine_not_allowed","message":"no"}'), { t: 'error', id: 's1', code: 'machine_not_allowed', message: 'no' });
  const online = parseEnvelope('{"t":"machine.online","machineId":"dsh-m1","name":"M1","at":5,"seq":2}');
  assert.deepEqual(online, { t: 'machine.online', machineId: 'dsh-m1', name: 'M1', at: 5, seq: 2 });
  const joined = parseEnvelope('{"t":"machine.joined","machineId":"dsh-m1","joinId":"j1","matchCode":"123456","name":"M1","at":5}');
  assert.equal(joined?.t, 'machine.joined');
  const row = parseEnvelope('{"t":"machine.row","row":{"id":"dsh-m1","name":"M1","online":true,"enter":"/api/v0/machines/dsh-m1/enter","pending":false,"matchCode":null,"joinId":null,"expiresAtMs":null,"expired":false}}');
  assert.equal(row?.t, 'machine.row');
  const record = parseEnvelope('{"t":"activity.record","id":9,"kind":"sign_in.ok","atMs":5,"actorKind":"account","detail":{},"seq":1}');
  assert.equal(record?.t, 'activity.record');
  // Malformed or unknown: null, never a throw.
  for (const bad of ['not json', '[]', 'null', '{"t":"wat"}', '{"t":"machine.online"}', '{"t":"machine.online","machineId":5,"at":1}', '{"t":"machine.joined","machineId":"m","at":1}', '{"t":"snapshot.begin","topic":"admin"}', '{"t":"resync","topics":"presence"}', '{"t":"activity.record","id":"9","kind":"k","atMs":1,"actorKind":"account"}', '{"t":"error","code":5,"message":"m"}']) {
    assert.equal(parseEnvelope(bad), null, bad);
  }
});

test('the topic of an envelope mirrors the Hub filter', () => {
  assert.equal(topicOfEnvelope('machine.online'), 'presence');
  assert.equal(topicOfEnvelope('machine.row'), 'presence');
  assert.equal(topicOfEnvelope('presence.invalidate'), 'presence');
  assert.equal(topicOfEnvelope('activity.record'), 'activity');
  assert.equal(topicOfEnvelope('subscribed'), null);
  assert.equal(topicOfEnvelope('resync'), null);
  assert.ok(isTopic('traffic') && !isTopic('admin'));
});

test('the uplink ops carry t, id, topics and the machine filter only when it names one', () => {
  assert.deepEqual(JSON.parse(subscribeOp('s1', ['presence'])), { t: 'subscribe', id: 's1', topics: ['presence'] });
  assert.deepEqual(JSON.parse(subscribeOp('s2', ['traffic'], 'all')), { t: 'subscribe', id: 's2', topics: ['traffic'] });
  assert.deepEqual(JSON.parse(subscribeOp('s3', ['traffic'], 'dsh-m1')), { t: 'subscribe', id: 's3', topics: ['traffic'], machine: 'dsh-m1' });
  assert.deepEqual(JSON.parse(unsubscribeOp('u1', ['presence'], 'dsh-m1')), { t: 'unsubscribe', id: 'u1', topics: ['presence'], machine: 'dsh-m1' });
  assert.deepEqual(JSON.parse(PING_OP), { t: 'ping' });
});
