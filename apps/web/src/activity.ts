// The Hub's audit trail in words (2026-12-06, docs/implement/hub-audit-2026-12-06.md): the records of
// GET /api/v0/admin/activity (every record, for an administrator) and GET /api/v0/account/activity (the
// account's own). A record is data the Hub wrote, with the account names and machine labels as they were at
// the time. Only known kinds and codes are put into words, through the `activity` texts (src/locales) in the
// reader's language; an unknown kind or code is shown as its code, so a record never writes a sentence of its
// own on the page, and a name is only ever a template's param. React escapes every name.

import { intlTag, type Locale, type MessageKey, type Params, type Translate } from './i18n/index.ts';

/** One record as the Hub answers it (audit::Record). */
export interface ActivityRecord {
  id: number;
  atMs: number;
  kind: string;
  /** `account`, `command_line`, `machine`, `hub` or `visitor`. */
  actorKind: string;
  actorAccountId: number | null;
  actorName: string | null;
  subjectAccountId: number | null;
  subjectName: string | null;
  machineId: string | null;
  machineLabel: string | null;
  /** The address the Hub saw for the actor; the account's own list leaves out the addresses of others. */
  ip: string | null;
  detail: Record<string, unknown>;
}

/** One page, newest first; `next` is the `before` of the following page, null on the last one. */
export interface ActivityPage {
  events: ActivityRecord[];
  next: number | null;
}

/** The groups an administrator narrows the list to (audit::group_kinds). */
export type ActivityGroup = 'invitations' | 'accounts' | 'pairing' | 'connections';

/** The groups with the key of each label, in the order the filter shows them. */
export const ACTIVITY_GROUPS: { value: ActivityGroup; label: MessageKey }[] = [
  { value: 'invitations', label: 'activity.group_invitations' },
  { value: 'accounts', label: 'activity.group_accounts' },
  { value: 'pairing', label: 'activity.group_pairing' },
  { value: 'connections', label: 'activity.group_connections' },
];

/** A time or a day as a sentence or a heading shows it: the reader's locale makes one, a test may give its own. */
export type Clock = (ms: number) => string;

/** The clock of a record's time in the given locale, as a row shows it. */
export function localTime(locale: Locale): Clock {
  return (ms) => new Date(ms).toLocaleString(intlTag(locale), { hour: 'numeric', minute: '2-digit', second: '2-digit' });
}

/** The clock of a record's day in the given locale, as a list's heading names it. */
export function localDate(locale: Locale): Clock {
  return (ms) => new Date(ms).toLocaleDateString(intlTag(locale), { weekday: 'short', year: 'numeric', month: 'short', day: 'numeric' });
}

/** The clock of the end a record names, to the minute, in the given locale. */
export function localEnd(locale: Locale): Clock {
  return (ms) => new Date(ms).toLocaleString(intlTag(locale), { year: 'numeric', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
}

/** The sign-in refusals the Hub records, each with the key of its words. */
const REFUSALS: Record<string, MessageKey> = {
  bad_credentials: 'activity.refusal_bad_credentials',
  totp_wrong: 'activity.refusal_totp_wrong',
  locked: 'activity.refusal_locked',
  account_disabled: 'activity.refusal_account_disabled',
  passkey_refused: 'activity.refusal_passkey_refused',
  challenge_unknown: 'activity.refusal_challenge_unknown',
};

/** Why a machine's tunnel closed (tunnel::socket), each code with the key of its words. */
const OFFLINE: Record<string, MessageKey> = {
  'peer-closed': 'activity.offline_peer_closed',
  'heartbeat-timeout': 'activity.offline_heartbeat_timeout',
  silent: 'activity.offline_silent',
  'read-error': 'activity.offline_broke',
  'write-error': 'activity.offline_broke',
  'tunnel-refused': 'activity.offline_tunnel_refused',
  'hub-close': 'activity.offline_hub_closed',
  'hub-dropped': 'activity.offline_hub_dropped',
  'gate-queue-closed': 'activity.offline_hub_closed',
};

const METHODS: Record<string, MessageKey> = { password: 'activity.method_password', passkey: 'activity.method_passkey' };

/** The units of a duration, each with its two forms. */
const UNITS = {
  day: { one: 'activity.duration_day_one', other: 'activity.duration_day_other' },
  hour: { one: 'activity.duration_hour_one', other: 'activity.duration_hour_other' },
  minute: { one: 'activity.duration_minute_one', other: 'activity.duration_minute_other' },
} as const;

function text(detail: Record<string, unknown>, key: string): string | null {
  const value = detail[key];
  return typeof value === 'string' && value.length > 0 ? value : null;
}

function number(detail: Record<string, unknown>, key: string): number | null {
  const value = detail[key];
  return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

function plural(count: number, unit: keyof typeof UNITS, t: Translate): string {
  return t(count === 1 ? UNITS[unit].one : UNITS[unit].other, { count });
}

/** A length of time to the minute: "under a minute", "5 minutes", "2 hours 5 minutes", "3 days 4 hours". */
export function duration(ms: number, t: Translate): string {
  const minutes = Math.floor(Math.max(0, ms) / 60_000);
  if (minutes < 1) return t('activity.duration_under_minute');
  const days = Math.floor(minutes / 1440);
  const hours = Math.floor((minutes % 1440) / 60);
  const rest = minutes % 60;
  const parts = [days > 0 ? plural(days, 'day', t) : null, hours > 0 ? plural(hours, 'hour', t) : null, rest > 0 && days === 0 ? plural(rest, 'minute', t) : null];
  return parts.filter((part): part is string => part !== null).join(' ');
}

/** A record's account by its name, else its number, else as "an account". */
function account(name: string | null, id: number | null, t: Translate): string {
  return name ?? (id !== null ? t('activity.account_numbered', { id }) : t('activity.account_any'));
}

function machineOf(record: ActivityRecord, t: Translate): string {
  return record.machineLabel || record.machineId || t('activity.machine_any');
}

/** Who did it, at the start of a sentence. */
function actorOf(record: ActivityRecord, t: Translate): string {
  switch (record.actorKind) {
    case 'account':
      return account(record.actorName, record.actorAccountId, t);
    case 'command_line':
      return t('activity.actor_command_line');
    case 'machine':
      return machineOf(record, t);
    case 'hub':
      return t('activity.actor_hub');
    default:
      return t('activity.actor_someone');
  }
}

/** The record in one sentence, in the reader's language. `end` (a Clock of the reader's locale) formats the
 *  ends a record names (an invitation's, an access's). */
export function describe(record: ActivityRecord, t: Translate, end: Clock): string {
  const detail = record.detail ?? {};
  const actor = actorOf(record, t);
  const subject = account(record.subjectName, record.subjectAccountId, t);
  const own = record.actorKind === 'account' && record.actorAccountId !== null && record.actorAccountId === record.subjectAccountId;
  const machine = machineOf(record, t);
  // The end a record names follows its sentence (", valid until Dec 18, 9:07 PM"); without one, nothing does.
  const until = (key: string, words: MessageKey): Params => {
    const at = number(detail, key);
    return { until: at === null ? '' : t(words, { end: end(at) }) };
  };
  switch (record.kind) {
    case 'invitation.issued': {
      // A link registers a passkey or sets a password (2026-12-06); a record that names no method, or one the page does
      // not know, is a passkey's, the only kind there was before.
      const password = text(detail, 'method') === 'password';
      return t(password ? (own ? 'activity.invitation_issued_own_password' : 'activity.invitation_issued_password') : own ? 'activity.invitation_issued_own' : 'activity.invitation_issued', { actor, subject, ...until('expiresAtMs', 'activity.until_valid') });
    }
    case 'invitation.used': {
      if (text(detail, 'method') === 'password') return t('activity.invitation_used_password', { subject });
      const passkey = text(detail, 'passkey');
      return passkey === null ? t('activity.invitation_used', { subject }) : t('activity.invitation_used_named', { subject, name: passkey });
    }
    case 'account.created': {
      const admin = detail.admin === true;
      const password = detail.passwordSet === true;
      return t(admin ? (password ? 'activity.account_created_admin_password' : 'activity.account_created_admin') : password ? 'activity.account_created_password' : 'activity.account_created', { actor, subject });
    }
    case 'account.deleted': {
      const removed = Array.isArray(detail.machinesRemoved) ? detail.machinesRemoved.length : 0;
      return t(removed === 0 ? 'activity.account_deleted' : removed === 1 ? 'activity.account_deleted_machines_one' : 'activity.account_deleted_machines_other', { actor, subject, count: removed });
    }
    case 'account.disabled':
      return t('activity.account_disabled', { actor, subject });
    case 'account.enabled':
      return t('activity.account_enabled', { actor, subject });
    case 'account.admin':
      return t(detail.admin === true ? 'activity.account_admin' : 'activity.account_member', { actor, subject });
    case 'account.password_changed':
      // A password set through an invitation link (2026-12-06) is its own sentence, for the account as for an administrator.
      if (text(detail, 'by') === 'invitation') return t('activity.password_changed_invitation', { subject });
      return t(own ? 'activity.password_changed_own' : 'activity.password_changed', { actor, subject });
    case 'account.second_factor_reset':
      return t('activity.second_factor_reset', { actor, subject });
    case 'totp.enabled':
      return t(own ? 'activity.totp_enabled_own' : 'activity.totp_enabled', { actor, subject });
    case 'totp.disabled':
      return t(own ? 'activity.totp_disabled_own' : 'activity.totp_disabled', { actor, subject });
    case 'sign_in.ok': {
      // A method the page does not know (or one named after an inherited property) is "a second factor".
      const named = text(detail, 'method');
      const method = named !== null && Object.hasOwn(METHODS, named) ? METHODS[named] : 'activity.method_other';
      return t(detail.keepSignedIn === true ? 'activity.sign_in_ok_kept' : 'activity.sign_in_ok', { subject, method: t(method) });
    }
    case 'sign_in.refused': {
      // A reason the page does not know stays a code; a record that names none says that it was refused.
      const code = text(detail, 'reason');
      const reason = code === null ? t('activity.refusal_default') : Object.hasOwn(REFUSALS, code) ? t(REFUSALS[code]) : code;
      return t(record.subjectAccountId !== null || record.subjectName !== null ? 'activity.sign_in_refused_as' : 'activity.sign_in_refused_unknown', { subject, reason });
    }
    case 'sign_out':
      return t('activity.sign_out', { actor });
    case 'session.revoked':
      // An account ended another of its own sessions from the Sessions card (2026-12-16).
      return t('activity.session_revoked', { actor });
    case 'machine.link_issued': {
      const name = text(detail, 'name');
      const valid = until('expiresAtMs', 'activity.until_valid');
      return name === null ? t('activity.link_issued', { actor, ...valid }) : t('activity.link_issued_named', { actor, name, ...valid });
    }
    case 'machine.joined':
      return t('activity.machine_joined', { machine, subject });
    case 'machine.confirmed':
      return t('activity.machine_confirmed', { actor, machine, ...until('expiresAtMs', 'activity.until_access') });
    case 'machine.rejected':
      return t(text(detail, 'reason') === 'match_code_wrong' ? 'activity.machine_rejected_code' : 'activity.machine_rejected', { actor, machine });
    case 'machine.allowed':
      return t('activity.machine_allowed', { actor, machine });
    case 'machine.access_granted':
      return t('activity.access_granted', { actor, subject, machine });
    case 'machine.access_renewed':
      return t('activity.access_renewed', { actor, machine, ...until('expiresAtMs', 'activity.until_now') });
    case 'machine.access_revoked':
      if (record.actorKind === 'machine') return t('activity.access_ended', { machine, subject });
      return t(own ? 'activity.access_given_up' : 'activity.access_revoked', { actor, subject, machine });
    case 'machine.access_expired':
      return t('activity.access_expired', { subject, machine });
    case 'machine.removed':
      return t('activity.machine_removed', { actor, machine });
    case 'machine.left':
      return t('activity.machine_left', { machine });
    case 'machine.online':
      return t('activity.machine_online', { machine });
    case 'machine.offline': {
      // A reason the page does not know stays a code.
      const code = text(detail, 'reason');
      const reason = code === null ? '' : Object.hasOwn(OFFLINE, code) ? t(OFFLINE[code]) : code;
      const since = number(detail, 'durationMs');
      const lasted = since === null ? '' : duration(since, t);
      return t(since === null ? (reason === '' ? 'activity.machine_offline' : 'activity.machine_offline_reason') : reason === '' ? 'activity.machine_offline_after' : 'activity.machine_offline_after_reason', { machine, duration: lasted, reason });
    }
    case 'machine.page_opened':
      return t('activity.page_opened', { actor, machine });
    default:
      return `${actor}: ${record.kind}`;
  }
}

/** A refused sign-in is the one record a reader should not miss. */
export function isWarning(record: ActivityRecord): boolean {
  return record.kind === 'sign_in.refused';
}

/** The records grouped by the day they happened on, in the order given (newest first); `day` (a Clock) names a day. */
export function byDay(records: ActivityRecord[], day: Clock): { day: string; records: ActivityRecord[] }[] {
  const days: { day: string; records: ActivityRecord[] }[] = [];
  for (const record of records) {
    const label = day(record.atMs);
    const last = days[days.length - 1];
    if (last && last.day === label) last.records.push(record);
    else days.push({ day: label, records: [record] });
  }
  return days;
}

/** The query of an activity request: only the values that are set, in a fixed order. */
export function activityQuery(params: { before?: number | null; limit?: number; kind?: ActivityGroup | null; account?: number | null; machine?: string | null }): string {
  const query = new URLSearchParams();
  if (params.kind) query.set('kind', params.kind);
  if (params.account) query.set('account', String(params.account));
  if (params.machine) query.set('machine', params.machine);
  if (params.before) query.set('before', String(params.before));
  if (params.limit) query.set('limit', String(params.limit));
  const encoded = query.toString();
  return encoded === '' ? '' : '?' + encoded;
}
