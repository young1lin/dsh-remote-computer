import assert from 'node:assert/strict';
import test from 'node:test';
import type { MachineSummary } from './api.ts';
import type { BusEnvelope, MachineRow } from './bus-frame.ts';
import { enterUrl, initialPresence, presenceReducer, rowToSummary, summaryFromJoined, type PresenceState } from './presence.ts';

const ROW: MachineRow = {
  id: 'dsh-m1', name: 'M1', online: true,
  enter: '/api/v0/machines/dsh-m1/enter',
  pending: false, matchCode: null, joinId: null,
  expiresAtMs: 1765000000000, expired: false,
};

function deliver(state: PresenceState, event: BusEnvelope): PresenceState {
  return presenceReducer(state, { type: 'delivery', event });
}

test('the enter URL is synthesized exactly like the Hub (unreserved segment bytes)', () => {
  assert.equal(enterUrl('dsh-abc123'), '/api/v0/machines/dsh-abc123/enter');
  assert.equal(enterUrl('m/a b'), '/api/v0/machines/m%2Fa%20b/enter');
  assert.equal(enterUrl('dsh-0123456789abcdef'), '/api/v0/machines/dsh-0123456789abcdef/enter');
});

test('a snapshot row becomes a list row; null enter and joinId become undefined', () => {
  const summary = rowToSummary(ROW);
  assert.deepEqual(summary, {
    id: 'dsh-m1', name: 'M1', online: true, enter: '/api/v0/machines/dsh-m1/enter',
    pending: false, matchCode: null, joinId: undefined, expiresAtMs: 1765000000000, expired: false,
  });
  const pending = rowToSummary({ ...ROW, online: false, enter: null, pending: true, matchCode: '123456', joinId: 'j1', expiresAtMs: null });
  assert.equal(pending.enter, undefined);
  assert.equal(pending.joinId, 'j1');
  assert.equal(pending.expiresAtMs, null);
});

test('the snapshot replaces the list wholesale at its end', () => {
  let state = presenceReducer(initialPresence, { type: 'rest', rows: [{ id: 'old', name: 'Old', online: false }] });
  assert.equal(state.loaded, true);
  state = presenceReducer(state, { type: 'snapshot-begin' });
  state = deliver(state, { t: 'machine.row', row: ROW });
  state = deliver(state, { t: 'machine.row', row: { ...ROW, id: 'dsh-m2', name: 'M2' } });
  assert.equal(state.rows.length, 1, 'the old list stays until the snapshot ends');
  state = presenceReducer(state, { type: 'snapshot-end' });
  assert.deepEqual(state.rows.map((r) => r.id), ['dsh-m1', 'dsh-m2']);
  assert.equal(state.collecting, false);
  // A row repeated in the snapshot merges by id, not appends.
  state = presenceReducer(state, { type: 'snapshot-begin' });
  state = deliver(state, { t: 'machine.row', row: ROW });
  state = deliver(state, { t: 'machine.row', row: { ...ROW, name: 'Renamed' } });
  state = presenceReducer(state, { type: 'snapshot-end' });
  assert.equal(state.rows.length, 1);
  assert.equal(state.rows[0].name, 'Renamed');
});

test('an online flip synthesizes the enter URL and carries the grant fields; offline keeps them', () => {
  let state = presenceReducer(initialPresence, { type: 'rest', rows: [{ ...rowToSummary(ROW), online: false, enter: undefined }] });
  state = deliver(state, { t: 'machine.online', machineId: 'dsh-m1', name: 'M1 new', at: 10 });
  assert.equal(state.rows[0].online, true);
  assert.equal(state.rows[0].name, 'M1 new');
  assert.equal(state.rows[0].enter, enterUrl('dsh-m1'));
  assert.equal(state.rows[0].expiresAtMs, 1765000000000, 'the snapshot expiry is carried');
  assert.equal(state.rows[0].expired, false);
  state = deliver(state, { t: 'machine.offline', machineId: 'dsh-m1', at: 20 });
  assert.equal(state.rows[0].online, false);
  assert.equal(state.rows[0].expiresAtMs, 1765000000000);
  // An online for an unknown machine creates a minimal row; an offline for one is ignored.
  state = deliver(state, { t: 'machine.online', machineId: 'dsh-m9', at: 30 });
  assert.equal(state.rows.length, 2);
  assert.equal(state.rows[1].enter, enterUrl('dsh-m9'));
  state = deliver(state, { t: 'machine.offline', machineId: 'dsh-unknown', at: 40 });
  assert.equal(state.rows.length, 2);
});

test('the join lifecycle: joined pending, confirmed granted, rejected/removed/left gone', () => {
  let state = presenceReducer(initialPresence, { type: 'rest', rows: [] });
  state = deliver(state, { t: 'machine.joined', machineId: 'dsh-m2', joinId: 'j1', matchCode: '123456', name: 'M2', at: 10 });
  const joined = state.rows[0];
  assert.equal(joined.pending, true);
  assert.equal(joined.joinId, 'j1');
  assert.equal(joined.matchCode, '123456');
  assert.equal(joined.enter, undefined);
  // A joined without a code (the key left the allowlist) carries null.
  state = deliver(state, { t: 'machine.joined', machineId: 'dsh-m2', joinId: 'j1', matchCode: null, name: 'M2', at: 11 });
  assert.equal(state.rows[0].matchCode, null);
  state = deliver(state, { t: 'machine.confirmed', machineId: 'dsh-m2', expiresAtMs: 1765000000000, at: 12 });
  const confirmed = state.rows[0];
  assert.equal(confirmed.pending, false);
  assert.equal(confirmed.joinId, undefined);
  assert.equal(confirmed.expiresAtMs, 1765000000000);
  assert.equal(confirmed.enter, enterUrl('dsh-m2'));
  // A confirm with no expiry is a never-expiring grant.
  state = deliver(state, { t: 'machine.confirmed', machineId: 'dsh-m2', expiresAtMs: null, at: 13 });
  assert.equal(state.rows[0].expiresAtMs, null);
  for (const t of ['machine.rejected', 'machine.removed', 'machine.left'] as const) {
    let gone = deliver(state, { t, machineId: 'dsh-m2', at: 20 });
    assert.equal(gone.rows.length, 0, t);
  }
  // A confirm for an unknown machine is ignored (the snapshot is authoritative): no row appears.
  state = deliver(state, { t: 'machine.confirmed', machineId: 'dsh-unknown', at: 30 });
  assert.equal(state.rows.length, 1);
  assert.ok(!state.rows.some((row) => row.id === 'dsh-unknown'));
});

test('an invalidate or a resync asks for a REST re-pull; the re-pull replaces the rows', () => {
  let state = presenceReducer(initialPresence, { type: 'rest', rows: [rowToSummary(ROW)] });
  state = deliver(state, { t: 'presence.invalidate', machineId: 'dsh-m1', at: 10 });
  assert.equal(state.stale, 1);
  state = presenceReducer(state, { type: 'resync' });
  assert.equal(state.stale, 2);
  const fresh: MachineSummary[] = [{ id: 'dsh-m1', name: 'Fresh', online: true }];
  state = presenceReducer(state, { type: 'rest', rows: fresh });
  assert.deepEqual(state.rows, fresh);
  assert.equal(state.stale, 2, 'the counter stays; the page effect keys on its change');
});

test('an out-of-order delta is dropped; an equal time applies (latest wins)', () => {
  let state = presenceReducer(initialPresence, { type: 'rest', rows: [rowToSummary(ROW)] });
  state = deliver(state, { t: 'machine.offline', machineId: 'dsh-m1', at: 100 });
  assert.equal(state.rows[0].online, false);
  state = deliver(state, { t: 'machine.online', machineId: 'dsh-m1', at: 90 });
  assert.equal(state.rows[0].online, false, 'the older online does not win');
  state = deliver(state, { t: 'machine.online', machineId: 'dsh-m1', at: 100 });
  assert.equal(state.rows[0].online, true, 'an equal time applies');
});

test('the joined summary the Add page matches by joinId', () => {
  const summary = summaryFromJoined({ t: 'machine.joined', machineId: 'dsh-m3', joinId: 'j9', matchCode: '654321', name: 'M3', at: 1 });
  assert.deepEqual(summary, {
    id: 'dsh-m3', name: 'M3', online: false, pending: true, joinId: 'j9', matchCode: '654321', expiresAtMs: null, expired: false,
  });
  const unnamed = summaryFromJoined({ t: 'machine.joined', machineId: 'dsh-m3', joinId: 'j9', matchCode: null, at: 1 });
  assert.equal(unnamed.name, 'dsh-m3', 'the id names a machine without a name');
  assert.equal(unnamed.matchCode, null);
});
