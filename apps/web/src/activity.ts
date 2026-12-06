// The Hub's audit trail in words (2026-12-06, docs/implement/hub-audit-2026-12-06.md): the records of
// GET /api/v0/admin/activity (every record, for an administrator) and GET /api/v0/account/activity (the
// account's own). A record is data the Hub wrote, with the account names and machine labels as they were at
// the time. Only known kinds and codes are put into words; an unknown kind or code is shown as its code, so a
// record never writes a sentence of its own on the page. React escapes every name.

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

export const ACTIVITY_GROUPS: { value: ActivityGroup; label: string }[] = [
  { value: 'invitations', label: 'Invitations' },
  { value: 'accounts', label: 'Account changes' },
  { value: 'pairing', label: 'Machines added and access' },
  { value: 'connections', label: 'Sign-ins and connections' },
];

/** The time of a record, or of an end it names, in the reader's locale. */
export type Clock = (ms: number) => string;

export const localTime: Clock = (ms) => new Date(ms).toLocaleString(undefined, { hour: 'numeric', minute: '2-digit', second: '2-digit' });
export const localDate: Clock = (ms) => new Date(ms).toLocaleDateString(undefined, { weekday: 'short', year: 'numeric', month: 'short', day: 'numeric' });
const localEnd: Clock = (ms) => new Date(ms).toLocaleString(undefined, { year: 'numeric', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });

/** The sign-in refusals the Hub records, in words. */
const REFUSALS: Record<string, string> = {
  bad_credentials: 'wrong account name or password',
  totp_wrong: 'wrong authenticator code',
  locked: 'the account is locked after too many failed attempts',
  account_disabled: 'the account is disabled',
  passkey_refused: 'the passkey was not accepted',
  challenge_unknown: 'the passkey prompt had expired or was already used',
};

/** Why a machine's tunnel closed (tunnel::socket), in words. */
const OFFLINE: Record<string, string> = {
  'peer-closed': 'the machine closed the connection',
  'heartbeat-timeout': 'the machine stopped answering',
  silent: 'the machine sent nothing in time',
  'read-error': 'the connection broke',
  'write-error': 'the connection broke',
  'tunnel-refused': 'the Hub refused what the machine sent',
  'hub-close': 'the Hub closed the connection',
  'hub-dropped': 'the Hub dropped a connection that fell behind',
  'gate-queue-closed': 'the Hub closed the connection',
};

const METHODS: Record<string, string> = { password: 'a password', passkey: 'a passkey' };

function text(detail: Record<string, unknown>, key: string): string | null {
  const value = detail[key];
  return typeof value === 'string' && value.length > 0 ? value : null;
}

function number(detail: Record<string, unknown>, key: string): number | null {
  const value = detail[key];
  return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

function plural(count: number, word: string): string {
  return `${count} ${word}${count === 1 ? '' : 's'}`;
}

/** A length of time to the minute: "under a minute", "5 minutes", "2 hours 5 minutes", "3 days 4 hours". */
export function duration(ms: number): string {
  const minutes = Math.floor(Math.max(0, ms) / 60_000);
  if (minutes < 1) return 'under a minute';
  const days = Math.floor(minutes / 1440);
  const hours = Math.floor((minutes % 1440) / 60);
  const rest = minutes % 60;
  const parts = [days > 0 ? plural(days, 'day') : null, hours > 0 ? plural(hours, 'hour') : null, rest > 0 && days === 0 ? plural(rest, 'minute') : null];
  return parts.filter((part): part is string => part !== null).join(' ');
}

function account(name: string | null, id: number | null): string {
  return name ?? (id !== null ? `account #${id}` : 'an account');
}

function machineOf(record: ActivityRecord): string {
  return record.machineLabel || record.machineId || 'a machine';
}

/** Who did it, at the start of a sentence. */
function actorOf(record: ActivityRecord): string {
  switch (record.actorKind) {
    case 'account':
      return account(record.actorName, record.actorAccountId);
    case 'command_line':
      return "The Hub's command line";
    case 'machine':
      return machineOf(record);
    case 'hub':
      return 'The Hub';
    default:
      return 'Someone';
  }
}

/** The record in one sentence. `end` formats the ends a record names (an invitation's, an access's). */
export function describe(record: ActivityRecord, end: Clock = localEnd): string {
  const detail = record.detail ?? {};
  const actor = actorOf(record);
  const subject = account(record.subjectName, record.subjectAccountId);
  const own = record.actorKind === 'account' && record.actorAccountId !== null && record.actorAccountId === record.subjectAccountId;
  const machine = machineOf(record);
  const until = (key: string, words: string) => {
    const at = number(detail, key);
    return at === null ? '' : `, ${words} ${end(at)}`;
  };
  switch (record.kind) {
    case 'invitation.issued':
      return (own ? `${actor} created an invitation link for a new passkey` : `${actor} created an invitation link for ${subject}`) + until('expiresAtMs', 'valid until');
    case 'invitation.used': {
      const passkey = text(detail, 'passkey');
      return `${subject} used an invitation link to register the passkey ${passkey === null ? '' : `"${passkey}"`}`.trimEnd();
    }
    case 'account.created': {
      const extras = [detail.admin === true ? 'as an administrator' : null, detail.passwordSet === true ? 'with a password' : null].filter((part) => part !== null);
      return [`${actor} created the account ${subject}`, ...extras].join(' ');
    }
    case 'account.deleted': {
      const removed = Array.isArray(detail.machinesRemoved) ? detail.machinesRemoved.length : 0;
      return `${actor} deleted the account ${subject}` + (removed > 0 ? ` and ${plural(removed, 'machine')} only it reached` : '');
    }
    case 'account.disabled':
      return `${actor} disabled the account ${subject}`;
    case 'account.enabled':
      return `${actor} enabled the account ${subject}`;
    case 'account.admin':
      return detail.admin === true ? `${actor} made ${subject} an administrator` : `${actor} made ${subject} a member`;
    case 'account.password_changed':
      return own ? `${actor} changed the account's password` : `${actor} set the password of ${subject}`;
    case 'account.second_factor_reset':
      return `${actor} reset the second factor of ${subject}`;
    case 'totp.enabled':
      return own ? `${actor} turned on the authenticator app` : `${actor} turned on the authenticator app of ${subject}`;
    case 'totp.disabled':
      return own ? `${actor} turned off the authenticator app` : `${actor} turned off the authenticator app of ${subject}`;
    case 'sign_in.ok': {
      const method = METHODS[text(detail, 'method') ?? ''] ?? 'a second factor';
      return `${subject} signed in with ${method}` + (detail.keepSignedIn === true ? ', kept signed in' : '');
    }
    case 'sign_in.refused': {
      const reason = text(detail, 'reason') ?? 'refused';
      const who = record.subjectAccountId !== null || record.subjectName !== null ? `as ${subject}` : 'with an unknown account name';
      return `A sign-in ${who} was refused: ${REFUSALS[reason] ?? reason}`;
    }
    case 'sign_out':
      return `${actor} signed out`;
    case 'machine.link_issued': {
      const name = text(detail, 'name');
      return `${actor} created a link to add a machine` + (name === null ? '' : ` named "${name}"`) + until('expiresAtMs', 'valid until');
    }
    case 'machine.joined':
      return `${machine} joined with a link of ${subject} and waits for its code to be confirmed`;
    case 'machine.confirmed':
      return `${actor} confirmed the code of ${machine}` + until('expiresAtMs', 'access until');
    case 'machine.rejected':
      return text(detail, 'reason') === 'match_code_wrong' ? `${actor} entered a code that does not match ${machine}` : `${actor} rejected ${machine}`;
    case 'machine.allowed':
      return `${actor} allowed the machine ${machine}`;
    case 'machine.access_granted':
      return `${actor} gave ${subject} access to ${machine}`;
    case 'machine.access_renewed':
      return `${actor} renewed the access to ${machine}` + until('expiresAtMs', 'now until');
    case 'machine.access_revoked':
      if (record.actorKind === 'machine') return `${machine} ended the access of ${subject}`;
      return own ? `${actor} gave up the access to ${machine}` : `${actor} revoked the access of ${subject} to ${machine}`;
    case 'machine.access_expired':
      return `The access of ${subject} to ${machine} expired`;
    case 'machine.removed':
      return `${actor} removed the machine ${machine}`;
    case 'machine.left':
      return `${machine} left the Hub`;
    case 'machine.online':
      return `${machine} came online`;
    case 'machine.offline': {
      const reason = text(detail, 'reason');
      const since = number(detail, 'durationMs');
      return `${machine} went offline` + (since === null ? '' : ` after ${duration(since)}`) + (reason === null ? '' : `: ${OFFLINE[reason] ?? reason}`);
    }
    case 'machine.page_opened':
      return `${actor} opened the page of ${machine}`;
    default:
      return `${actor}: ${record.kind}`;
  }
}

/** A refused sign-in is the one record a reader should not miss. */
export function isWarning(record: ActivityRecord): boolean {
  return record.kind === 'sign_in.refused';
}

/** The records grouped by the local day they happened on, in the order given (newest first). */
export function byDay(records: ActivityRecord[], day: Clock = localDate): { day: string; records: ActivityRecord[] }[] {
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
