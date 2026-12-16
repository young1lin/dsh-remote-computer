import assert from 'node:assert/strict';
import test from 'node:test';
import { activityQuery, byDay, describe, duration, localDate, localTime, type ActivityRecord } from './activity.ts';
import { translate, type Translate } from './i18n/index.ts';

/** The English texts, as the page shows them. */
const en: Translate = (key, params) => translate('en', key, params);
/** The Chinese texts, for the check that reads no Chinese itself. */
const zh: Translate = (key, params) => translate('zh', key, params);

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

test('the records of an invitation read as who issued it, for whom, and the passkey it registered or the password it set', () => {
  const end = Date.UTC(2026, 11, 6, 9, 45);
  assert.equal(describe(record('invitation.issued', { detail: { expiresAtMs: end } }), en, iso), 'lead created an invitation link for a new passkey, valid until 2026-12-06T09:45:00.000Z');
  assert.equal(describe(record('invitation.issued', other), en, iso), 'lead created an invitation link for member');
  assert.equal(describe(record('invitation.issued', { actorKind: 'command_line', actorAccountId: null, actorName: null, ...other }), en, iso), "The Hub's command line created an invitation link for member");
  assert.equal(describe(record('invitation.used', { ...other, actorAccountId: 2, actorName: 'member', detail: { passkey: 'Phone' } }), en, iso), 'member used an invitation link to register the passkey "Phone"');
  assert.equal(describe(record('invitation.used', { ...other, actorAccountId: 2, actorName: 'member' }), en, iso), 'member used an invitation link to register the passkey');
  // A link that sets a password says so; a record that names no method, or one the page does not know, is a passkey's.
  assert.equal(describe(record('invitation.issued', { detail: { method: 'password' } }), en, iso), 'lead created an invitation link for a new password');
  assert.equal(describe(record('invitation.issued', { ...other, detail: { method: 'password', expiresAtMs: end } }), en, iso), 'lead created an invitation link for member to set a password, valid until 2026-12-06T09:45:00.000Z');
  assert.equal(describe(record('invitation.used', { ...other, actorAccountId: 2, actorName: 'member', detail: { method: 'password' } }), en, iso), 'member used a password invitation link');
  assert.equal(describe(record('invitation.issued', { detail: { method: 'carrier pigeon' } }), en, iso), 'lead created an invitation link for a new passkey');
});

test('a sign-in names its method, and a refusal its known reason only', () => {
  assert.equal(describe(record('sign_in.ok', { detail: { method: 'passkey', keepSignedIn: true } }), en, iso), 'lead signed in with a passkey, kept signed in');
  assert.equal(describe(record('sign_in.ok', { detail: { method: 'password', keepSignedIn: false } }), en, iso), 'lead signed in with a password');
  assert.equal(describe(record('sign_in.ok', { detail: { method: 'carrier pigeon' } }), en, iso), 'lead signed in with a second factor');
  // A method named after an inherited property is a code too, not a function.
  assert.equal(describe(record('sign_in.ok', { detail: { method: 'constructor' } }), en, iso), 'lead signed in with a second factor');
  const refused = { actorKind: 'visitor', actorAccountId: null, actorName: null };
  assert.equal(describe(record('sign_in.refused', { ...refused, detail: { method: 'password', reason: 'totp_wrong' } }), en, iso), 'A sign-in as lead was refused: wrong authenticator code');
  assert.equal(describe(record('sign_in.refused', { ...refused, subjectAccountId: null, subjectName: null, detail: { reason: 'bad_credentials' } }), en, iso), 'A sign-in with an unknown account name was refused: wrong account name or password');
  assert.equal(describe(record('sign_in.refused', { ...refused }), en, iso), 'A sign-in as lead was refused: refused');
  // A code the page does not know stays a code.
  assert.equal(describe(record('sign_in.refused', { ...refused, detail: { reason: 'Call this number' } }), en, iso), 'A sign-in as lead was refused: Call this number');
});

test('account changes read as the actor doing them to the subject', () => {
  assert.equal(describe(record('account.created', { ...other, detail: { admin: true, passwordSet: true } }), en, iso), 'lead created the account member as an administrator with a password');
  assert.equal(describe(record('account.created', { ...other, detail: { admin: true, passwordSet: false } }), en, iso), 'lead created the account member as an administrator');
  assert.equal(describe(record('account.created', { ...other, detail: { admin: false, passwordSet: true } }), en, iso), 'lead created the account member with a password');
  assert.equal(describe(record('account.created', { ...other, detail: { admin: false, passwordSet: false } }), en, iso), 'lead created the account member');
  assert.equal(describe(record('account.deleted', { ...other, detail: { machinesRemoved: [{ machineId: 'm1' }], sessionsEnded: 2 } }), en, iso), 'lead deleted the account member and 1 machine only it reached');
  assert.equal(describe(record('account.deleted', { ...other, detail: { machinesRemoved: [{ machineId: 'm1' }, { machineId: 'm2' }] } }), en, iso), 'lead deleted the account member and 2 machines only it reached');
  assert.equal(describe(record('account.deleted', { ...other, detail: { sessionsEnded: 2 } }), en, iso), 'lead deleted the account member');
  assert.equal(describe(record('account.admin', { ...other, detail: { admin: true } }), en, iso), 'lead made member an administrator');
  assert.equal(describe(record('account.admin', { ...other, detail: { admin: false } }), en, iso), 'lead made member a member');
  assert.equal(describe(record('account.password_changed', { detail: { by: 'self' } }), en, iso), "lead changed the account's password");
  assert.equal(describe(record('account.password_changed', { ...other, detail: { by: 'administrator' } }), en, iso), 'lead set the password of member');
  // A password set through an invitation link reads the same for the account and for an administrator.
  assert.equal(describe(record('account.password_changed', { detail: { by: 'invitation' } }), en, iso), 'lead set a password through an invitation link');
  assert.equal(describe(record('account.password_changed', { ...other, actorKind: 'visitor', actorAccountId: null, actorName: null, detail: { by: 'invitation' } }), en, iso), 'member set a password through an invitation link');
  assert.equal(describe(record('totp.enabled'), en, iso), 'lead turned on the authenticator app');
  assert.equal(describe(record('totp.disabled', { actorKind: 'command_line', actorAccountId: null, actorName: null }), en, iso), "The Hub's command line turned off the authenticator app of lead");
});

test('pairing and access read with the machine by its label, or its id without one', () => {
  const joined = record('machine.joined', { ...studio, actorKind: 'machine', actorAccountId: null, actorName: null });
  assert.equal(describe(joined, en, iso), 'Studio PC joined with a link of lead and waits for its code to be confirmed');
  assert.equal(describe({ ...joined, machineLabel: null }, en, iso), 'dsh-0123456789ab joined with a link of lead and waits for its code to be confirmed');
  assert.equal(describe({ ...joined, machineLabel: null, machineId: null }, en, iso), 'a machine joined with a link of lead and waits for its code to be confirmed');
  assert.equal(describe(record('machine.link_issued', { detail: { name: "Lead's laptop" } }), en, iso), 'lead created a link to add a machine named "Lead\'s laptop"');
  assert.equal(describe(record('machine.link_issued', { detail: { name: "Lead's laptop", expiresAtMs: 1 } }), en, iso), 'lead created a link to add a machine named "Lead\'s laptop", valid until 1970-01-01T00:00:00.001Z');
  assert.equal(describe(record('machine.rejected', { ...studio, detail: { reason: 'match_code_wrong' } }), en, iso), 'lead entered a code that does not match Studio PC');
  assert.equal(describe(record('machine.access_revoked', studio), en, iso), 'lead gave up the access to Studio PC');
  assert.equal(describe(record('machine.access_revoked', { ...studio, ...other }), en, iso), 'lead revoked the access of member to Studio PC');
  assert.equal(describe(record('machine.access_revoked', { ...studio, actorKind: 'machine', actorAccountId: null, actorName: null }), en, iso), 'Studio PC ended the access of lead');
  assert.equal(describe(record('machine.access_expired', { ...studio, actorKind: 'hub', actorAccountId: null, actorName: null }), en, iso), 'The access of lead to Studio PC expired');
});

test('a connection reads as online, offline with how long and why, and a page opened', () => {
  const machine = { ...studio, actorKind: 'machine', actorAccountId: null, actorName: null, subjectAccountId: null, subjectName: null };
  assert.equal(describe(record('machine.online', machine), en, iso), 'Studio PC came online');
  assert.equal(describe(record('machine.offline', { ...machine, detail: { reason: 'heartbeat-timeout', durationMs: 7_500_000 } }), en, iso), 'Studio PC went offline after 2 hours 5 minutes: the machine stopped answering');
  assert.equal(describe(record('machine.offline', { ...machine, detail: { reason: 'read-error' } }), en, iso), 'Studio PC went offline: the connection broke');
  assert.equal(describe(record('machine.offline', { ...machine, detail: { durationMs: 60_000 } }), en, iso), 'Studio PC went offline after 1 minute');
  assert.equal(describe(record('machine.offline', machine), en, iso), 'Studio PC went offline');
  assert.equal(describe(record('machine.page_opened', studio), en, iso), 'lead opened the page of Studio PC');
  assert.equal(describe(record('session.revoked', studio), en, iso), 'lead ended another signed-in session of this account');
  // A kind the page does not know stays a code.
  assert.equal(describe(record('something.new', studio), en, iso), 'lead: something.new');
});

test('every kind the page knows reads in Chinese too, with no placeholder left', () => {
  const kinds: [string, Record<string, unknown>][] = [
    ['invitation.issued', { expiresAtMs: 1 }], ['invitation.issued', { expiresAtMs: 1, method: 'password' }], ['invitation.used', { passkey: 'Phone' }], ['invitation.used', {}], ['invitation.used', { method: 'password' }],
    ['account.created', { admin: true, passwordSet: true }], ['account.deleted', { machinesRemoved: [{ machineId: 'm1' }] }], ['account.disabled', {}], ['account.enabled', {}],
    ['account.admin', { admin: false }], ['account.password_changed', {}], ['account.password_changed', { by: 'invitation' }], ['account.second_factor_reset', {}], ['totp.enabled', {}], ['totp.disabled', {}],
    ['sign_in.ok', { method: 'password', keepSignedIn: true }], ['sign_in.ok', { method: 'carrier pigeon' }], ['sign_in.refused', { reason: 'locked' }], ['sign_in.refused', {}],
    ['sign_out', {}], ['session.revoked', {}], ['machine.link_issued', { name: 'Laptop', expiresAtMs: 1 }], ['machine.link_issued', {}], ['machine.joined', {}], ['machine.confirmed', { expiresAtMs: 1 }],
    ['machine.rejected', { reason: 'match_code_wrong' }], ['machine.rejected', {}], ['machine.allowed', {}], ['machine.access_granted', {}], ['machine.access_renewed', { expiresAtMs: 1 }],
    ['machine.access_revoked', {}], ['machine.access_expired', {}], ['machine.removed', {}], ['machine.left', {}], ['machine.online', {}],
    ['machine.offline', { reason: 'hub-dropped', durationMs: 125 * 60_000 }], ['machine.offline', { reason: 'carrier pigeon' }], ['machine.page_opened', {}],
  ];
  for (const [kind, detail] of kinds) {
    for (const fields of [{}, other, { actorKind: 'hub', actorAccountId: null, actorName: null }]) {
      const text = describe(record(kind, { ...studio, ...fields, detail }), zh, iso);
      assert.ok(/\p{Script=Han}/u.test(text), kind + ' reads in Chinese');
      assert.equal(/\{\w+\}/.test(text), false, kind + ' leaves a placeholder: ' + text);
    }
  }
});

test('the clocks read the locale they are given', () => {
  const at = Date.UTC(2026, 11, 6, 9, 30);
  assert.match(localDate('en')(at), /2026/);
  assert.match(localDate('zh')(at), /2026/);
  assert.equal(/\p{Script=Han}/u.test(localDate('en')(at)), false);
  assert.equal(/\p{Script=Han}/u.test(localDate('zh')(at)), true);
  assert.match(localTime('en')(at), /:\d{2}:\d{2}/);
  assert.notEqual(localTime('en')(at), localTime('zh')(at));
});

test('durations, days and queries', () => {
  assert.equal(duration(30_000, en), 'under a minute');
  assert.equal(duration(60_000, en), '1 minute');
  assert.equal(duration(90_000, en), '1 minute');
  assert.equal(duration(3 * 86_400_000 + 4 * 3_600_000 + 59_000 * 60, en), '3 days 4 hours');
  const days = byDay([record('a', { id: 3, atMs: Date.UTC(2026, 11, 6, 10) }), record('b', { id: 2, atMs: Date.UTC(2026, 11, 6, 9) }), record('c', { id: 1, atMs: Date.UTC(2026, 11, 5, 9) })], (ms) => iso(ms).slice(0, 10));
  assert.deepEqual(days.map((day) => [day.day, day.records.map((one) => one.id)]), [['2026-12-06', [3, 2]], ['2026-12-05', [1]]]);
  assert.equal(activityQuery({}), '');
  assert.equal(activityQuery({ kind: 'pairing', account: 2, machine: 'dsh-0123456789ab', before: 40, limit: 50 }), '?kind=pairing&account=2&machine=dsh-0123456789ab&before=40&limit=50');
  assert.equal(activityQuery({ kind: null, account: null, machine: '', before: null }), '');
});
