import assert from 'node:assert/strict';
import test from 'node:test';
import { activityQuery, byDay, describe, duration, type ActivityRecord } from './activity.ts';

const iso = (ms: number) => new Date(ms).toISOString();

function record(kind: string, fields: Partial<ActivityRecord> = {}): ActivityRecord {
  return {
    id: 1,
    atMs: Date.UTC(2026, 11, 6, 9, 30),
    kind,
    actorKind: 'account',
    actorAccountId: 1,
    actorName: 'lead',
    subjectAccountId: 1,
    subjectName: 'lead',
    machineId: null,
    machineLabel: null,
    ip: null,
    detail: {},
    ...fields,
  };
}

const other = { subjectAccountId: 2, subjectName: 'member' };
const studio = { machineId: 'dsh-0123456789ab', machineLabel: 'Studio PC' };

test('the records of an invitation read as who issued it, for whom, and the passkey it registered', () => {
  const end = Date.UTC(2026, 11, 6, 9, 45);
  assert.equal(describe(record('invitation.issued', { detail: { expiresAtMs: end } }), iso), 'lead created an invitation link for a new passkey, valid until 2026-12-06T09:45:00.000Z');
  assert.equal(describe(record('invitation.issued', other)), 'lead created an invitation link for member');
  assert.equal(describe(record('invitation.issued', { actorKind: 'command_line', actorAccountId: null, actorName: null, ...other })), "The Hub's command line created an invitation link for member");
  assert.equal(describe(record('invitation.used', { ...other, actorAccountId: 2, actorName: 'member', detail: { passkey: 'Phone' } })), 'member used an invitation link to register the passkey "Phone"');
});

test('a sign-in names its method, and a refusal its known reason only', () => {
  assert.equal(describe(record('sign_in.ok', { detail: { method: 'passkey', keepSignedIn: true } })), 'lead signed in with a passkey, kept signed in');
  assert.equal(describe(record('sign_in.ok', { detail: { method: 'password', keepSignedIn: false } })), 'lead signed in with a password');
  const refused = { actorKind: 'visitor', actorAccountId: null, actorName: null };
  assert.equal(describe(record('sign_in.refused', { ...refused, detail: { method: 'password', reason: 'totp_wrong' } })), 'A sign-in as lead was refused: wrong authenticator code');
  assert.equal(describe(record('sign_in.refused', { ...refused, subjectAccountId: null, subjectName: null, detail: { reason: 'bad_credentials' } })), 'A sign-in with an unknown account name was refused: wrong account name or password');
  // A code the page does not know stays a code.
  assert.equal(describe(record('sign_in.refused', { ...refused, detail: { reason: 'Call this number' } })), 'A sign-in as lead was refused: Call this number');
});

test('account changes read as the actor doing them to the subject', () => {
  assert.equal(describe(record('account.created', { ...other, detail: { admin: true, passwordSet: true } })), 'lead created the account member as an administrator with a password');
  assert.equal(describe(record('account.created', { ...other, detail: { admin: false, passwordSet: false } })), 'lead created the account member');
  assert.equal(describe(record('account.deleted', { ...other, detail: { machinesRemoved: [{ machineId: 'm1' }], sessionsEnded: 2 } })), 'lead deleted the account member and 1 machine only it reached');
  assert.equal(describe(record('account.admin', { ...other, detail: { admin: false } })), 'lead made member a member');
  assert.equal(describe(record('account.password_changed', { detail: { by: 'self' } })), "lead changed the account's password");
  assert.equal(describe(record('account.password_changed', { ...other, detail: { by: 'administrator' } })), 'lead set the password of member');
  assert.equal(describe(record('totp.enabled')), 'lead turned on the authenticator app');
  assert.equal(describe(record('totp.disabled', { actorKind: 'command_line', actorAccountId: null, actorName: null })), "The Hub's command line turned off the authenticator app of lead");
});

test('pairing and access read with the machine by its label, or its id without one', () => {
  const joined = record('machine.joined', { ...studio, actorKind: 'machine', actorAccountId: null, actorName: null });
  assert.equal(describe(joined), 'Studio PC joined with a link of lead and waits for its code to be confirmed');
  assert.equal(describe({ ...joined, machineLabel: null }), 'dsh-0123456789ab joined with a link of lead and waits for its code to be confirmed');
  assert.equal(describe(record('machine.link_issued', { detail: { name: "Lead's laptop" } })), 'lead created a link to add a machine named "Lead\'s laptop"');
  assert.equal(describe(record('machine.rejected', { ...studio, detail: { reason: 'match_code_wrong' } })), 'lead entered a code that does not match Studio PC');
  assert.equal(describe(record('machine.access_revoked', studio)), 'lead gave up the access to Studio PC');
  assert.equal(describe(record('machine.access_revoked', { ...studio, ...other })), 'lead revoked the access of member to Studio PC');
  assert.equal(describe(record('machine.access_revoked', { ...studio, actorKind: 'machine', actorAccountId: null, actorName: null })), 'Studio PC ended the access of lead');
  assert.equal(describe(record('machine.access_expired', { ...studio, actorKind: 'hub', actorAccountId: null, actorName: null })), 'The access of lead to Studio PC expired');
});

test('a connection reads as online, offline with how long and why, and a page opened', () => {
  const machine = { ...studio, actorKind: 'machine', actorAccountId: null, actorName: null, subjectAccountId: null, subjectName: null };
  assert.equal(describe(record('machine.online', machine)), 'Studio PC came online');
  assert.equal(describe(record('machine.offline', { ...machine, detail: { reason: 'heartbeat-timeout', durationMs: 7_500_000 } })), 'Studio PC went offline after 2 hours 5 minutes: the machine stopped answering');
  assert.equal(describe(record('machine.page_opened', studio)), 'lead opened the page of Studio PC');
  assert.equal(describe(record('something.new', studio)), 'lead: something.new');
});

test('durations, days and queries', () => {
  assert.equal(duration(30_000), 'under a minute');
  assert.equal(duration(60_000), '1 minute');
  assert.equal(duration(3 * 86_400_000 + 4 * 3_600_000 + 59_000 * 60), '3 days 4 hours');
  const days = byDay([record('a', { id: 3, atMs: Date.UTC(2026, 11, 6, 10) }), record('b', { id: 2, atMs: Date.UTC(2026, 11, 6, 9) }), record('c', { id: 1, atMs: Date.UTC(2026, 11, 5, 9) })], (ms) => iso(ms).slice(0, 10));
  assert.deepEqual(days.map((day) => [day.day, day.records.map((one) => one.id)]), [['2026-12-06', [3, 2]], ['2026-12-05', [1]]]);
  assert.equal(activityQuery({}), '');
  assert.equal(activityQuery({ kind: 'pairing', account: 2, machine: 'dsh-0123456789ab', before: 40, limit: 50 }), '?kind=pairing&account=2&machine=dsh-0123456789ab&before=40&limit=50');
  assert.equal(activityQuery({ kind: null, account: null, machine: '', before: null }), '');
});
