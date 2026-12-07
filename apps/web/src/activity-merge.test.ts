import assert from 'node:assert/strict';
import test from 'node:test';
import type { ActivityRecord } from './activity.ts';
import { mergeLive, recordFromEnvelope } from './activity-merge.ts';

const record = (id: number, atMs: number, kind = 'sign_in.ok'): ActivityRecord => ({
  id, atMs, kind, actorKind: 'account',
  actorAccountId: 7, actorName: 'Alice', subjectAccountId: 7, subjectName: 'Alice',
  machineId: null, machineLabel: null, ip: null, detail: {},
});

test('the envelope becomes a record: the own feed has no account ids or names', () => {
  const converted = recordFromEnvelope({ t: 'activity.record', id: 9, kind: 'machine.online', atMs: 1765000000000, actorKind: 'machine', machineId: 'dsh-m1', machineLabel: 'M1', detail: { reason: 'silent' }, seq: 3 });
  assert.deepEqual(converted, {
    id: 9, atMs: 1765000000000, kind: 'machine.online', actorKind: 'machine',
    actorAccountId: null, actorName: null, subjectAccountId: null, subjectName: null,
    machineId: 'dsh-m1', machineLabel: 'M1', ip: null, detail: { reason: 'silent' },
  });
  const bare = recordFromEnvelope({ t: 'activity.record', id: 10, kind: 'sign_in.ok', atMs: 1, actorKind: 'account' });
  assert.deepEqual(bare.detail, {});
  assert.equal(bare.machineId, null);
  assert.equal(bare.ip, null);
  const masked = recordFromEnvelope({ t: 'activity.record', id: 11, kind: 'sign_in.refused', atMs: 1, actorKind: 'visitor', ip: '203.0.113.9' });
  assert.equal(masked.ip, '203.0.113.9', 'the Hub already masked it; the client keeps what rides');
});

test('live records prepend newest first, deduped by id against the snapshot', () => {
  const shown = [record(30, 3000), record(20, 2000), record(10, 1000)];
  const merged = mergeLive(shown, [record(20, 2000), record(40, 4000)]);
  assert.deepEqual(merged.map((r) => r.id), [40, 30, 20, 10], 'the duplicate stays once, the new one leads');
  assert.equal(merged[2].actorName, 'Alice', 'the snapshot record keeps its fields');
  // Two live records arrive oldest first; the list stays newest first.
  const two = mergeLive(shown, [record(40, 4000), record(50, 5000)]);
  assert.deepEqual(two.map((r) => r.id), [50, 40, 30, 20, 10]);
  // A live record older than the shown head still lands in id order, not blindly on top.
  const older = mergeLive(shown, [record(15, 1500)]);
  assert.deepEqual(older.map((r) => r.id), [30, 20, 15, 10]);
});

test('the merge of nothing changes nothing; an empty snapshot takes the live list', () => {
  const shown = [record(30, 3000)];
  assert.deepEqual(mergeLive(shown, []), shown);
  assert.deepEqual(mergeLive([], [record(2, 2), record(1, 1)]).map((r) => r.id), [2, 1]);
  assert.deepEqual(mergeLive([], []), []);
  // Duplicates within the incoming batch collapse too.
  assert.deepEqual(mergeLive([], [record(5, 5), record(5, 5)]).map((r) => r.id), [5]);
});
