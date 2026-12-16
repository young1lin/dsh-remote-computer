// The Hub's account API: same-origin fetch with the session cookie. Every mutating request
// carries the header the Hub requires of it (a cross-site form cannot, and the Hub answers no
// CORS preflight). Errors keep the Hub's code and retry hint for the page to show. The API covers
// the passkey and the account-and-password sign-in with two-step codes, the proof of a second
// factor, the account's own password, join tickets and grants, the administrator's accounts, and the
// audit trail (every record for an administrator, the account's own for everyone).

import { activityQuery, type ActivityGroup, type ActivityPage } from './activity.ts';

// A refusal keeps the Hub's code and retry hint; its words are the reader's language (src/api-message.ts).
import { ApiError } from './api-error.ts';

export { ApiError };
export { apiMessage as messageOf, joinMessage as joinRefusal } from './api-message.ts';

import { trafficQuery, type AccountTrafficView, type TrafficAggregation, type TrafficQueryParams } from './traffic.ts';

export type { AccountTrafficView, TrafficAggregation, TrafficPeriod, TrafficQueryParams, TrafficTrend, TrafficTrendPoint } from './traffic.ts';
export interface Whoami {
  account: string;
  sessionExpiresAt: number;
  /** The account manages the Hub's accounts (2026-12-05): the first account is one. The Users page is its own. */
  admin: boolean;
  /** Two-step sign-in (TOTP) is on for the account: every password sign-in then asks for its 6-digit code. */
  totpEnabled: boolean;
  /** Until when the trust of this device opens machines, revokes and renews without a fresh proof, epoch ms: a proof
   *  the account asked to remember ("Trust this device", seven days; owner decision of 2026-12-16, which replaced the
   *  ten minutes of 2026-12-03 20:45). Null without a live trust from this request's address. */
  rememberedProofUntil: number | null;
  /** Until when the sign-in's own proof opens one machine on this device, epoch ms; null once an Open spent it, after
   *  its sixty seconds, from another address, or when the sign-in was a password alone (owner decision of
   *  2026-12-15: the code the sign-in took cannot be entered again, so the first Open waited for the next one). It
   *  covers no revoke and no renewal. */
  signInProofUntil: number | null;
  /** The account's registered passkeys. */
  passkeys: number;
  /** A second factor is set up: an authenticator app or a passkey (owner rule of 2026-12-03 20:35). Until then the
   *  Hub keeps machines and account management locked and the web shows the notice that asks for one. */
  secondFactorOn: boolean;
  /** This Hub can register and verify passkeys: false on an IP origin (browsers refuse an IP literal as the passkey's
   *  relying party), where the authenticator app is the second factor and a domain name turns passkeys on. */
  passkeysAvailable: boolean;
}

/** How long a grant lasts (owner rule of 2026-12-03 21:10): a number of days, or null for never. */
export type MachineDays = 7 | 30 | 90 | 365 | null;

/** The choices of the lifetime selector, in its order; 90 days is the default. */
export const LIFETIMES: MachineDays[] = [7, 30, 90, 365, null];

/** A machine this account may open through the Hub (GET /api/v0/machines, page-tunnel/0): its grant, its tunnel
 *  state, and the enter link while it is online. A grant has no level (owner decision of 2026-12-03): a grant
 *  is a grant. A row the plugin just joined and the account has not confirmed yet is pending (owner rule of
 *  2026-12-03 21:10): it carries the code to compare, and cannot be opened; a grant ends at expiresAtMs (null:
 *  never) and is then expired until it is renewed. The code binds the ticket and the key of the device that took
 *  it (Q5 of the 2026-12-04 flow review): null when that key is no longer on the allowlist, and such a row can
 *  only be rejected. joinId ties a pending row to the ticket the Add page issued (JoinTicket.joinId). */
export interface MachineSummary {
  id: string;
  name: string;
  online: boolean;
  enter?: string;
  pending?: boolean;
  matchCode?: string | null;
  joinId?: string;
  expiresAtMs?: number | null;
  expired?: boolean;
}

export interface Machines {
  machines: MachineSummary[];
}

/** POST /api/v0/machines/join: a join ticket for a machine, shown once. The url is for the Remote Computer plugin
 *  on that machine (/add#ticket=...); the machine joins under this account. It carries no
 *  code: the matching code binds the ticket and the key of the device that takes it, so it exists only once a
 *  machine has joined, on the pending row with this joinId. */
export interface JoinTicket {
  ticket: string;
  url: string;
  expiresAt: number;
  joinId: string;
}

/** POST /api/v0/prove (Hub commit f0a5163): the time of the proof, how long it opens (a minute for one use, seven
 *  days when the account asked to trust this device, which whoami.rememberedProofUntil then reports), whether it
 *  was remembered, and which factor answered. A remembered proof also sets the session cookie again with the
 *  longer life. Refusals: 401 totp_wrong, 400 totp_off (the authenticator app is off: the passkey is then the only
 *  way), 409 no_passkey, 423 locked. */
export interface Proof {
  provedAt: number;
  validForMs: number;
  remember?: boolean;
  factor?: 'totp' | 'passkey';
}

/** One live session of the account (GET /api/v0/account/sessions, 2026-12-16): the browser's User-Agent excerpt, the
 *  address of the sign-in, the latest address a request of it came from (null for a session that predates the
 *  addresses), when it was signed in and last used, when it ends, and when its trusted device's trust ends (null:
 *  none). The answer's `current` names the row of the browser that asked. */
export interface SessionSummary {
  id: string;
  client: string | null;
  signInIp: string | null;
  lastIp: string | null;
  createdAtMs: number;
  lastSeenAtMs: number;
  expiresAtMs: number;
  revokedAtMs: number | null;
  trustedUntilMs: number | null;
}

export interface Sessions {
  current: string;
  sessions: SessionSummary[];
}

export interface PasskeySummary {
  id: number;
  name: string;
  algorithm: string;
  createdAtMs: number;
  lastUsedAtMs: number | null;
}

/** GET /api/v0/passkeys: the signed-in account's passkeys (the Sign-in security page). */
export interface Passkeys {
  account: string;
  passkeys: PasskeySummary[];
}

/** What an invitation link lets the person do at /register (owner decision of 2026-12-06): register a passkey, or set the
 *  account's password, the way in on a Hub reached at an IP address, where browsers refuse passkeys. The person who
 *  invites chooses per link; the Hub's default is a password where it has no passkeys, else a passkey. */
export type InvitationMethod = 'passkey' | 'password';

/** An invitation link (POST /api/v0/invitations, POST /api/v0/admin/accounts/{name}/invitation): the URL carries its token
 *  once (15 minutes) and looks the same for both methods (/register#invitation=<token>&account=<name>). */
export interface Invitation {
  account: string;
  url: string;
  expiresAt: number;
  method: InvitationMethod;
}

/** A machine only one account reaches: deleting that account removes it with the account. */
export interface OwnMachine {
  machineId: string;
  /** The name the join asked for; possibly empty. */
  label: string;
}

/** An account as the administrator's Users page shows it (GET /api/v0/admin/accounts, 2026-12-05). */
export interface AccountView {
  id: number;
  name: string;
  hasPassword: boolean;
  /** Until when failed sign-ins lock the account out, epoch ms; null when no lock was set. */
  lockedUntilMs: number | null;
  createdAtMs: number;
  disabledAtMs: number | null;
  admin: boolean;
  totpEnabled: boolean;
  passkeys: number;
  /** The machines only this account reaches. */
  machines: OwnMachine[];
}

export interface AdminAccounts {
  accounts: AccountView[];
  passkeysAvailable: boolean;
}

/** The six byte counters of one traffic row (browser wire and original, tunnel; in and out) and their wire total. */
export interface TrafficCounters {
  browserWireIn: number;
  browserWireOut: number;
  browserOrigIn: number;
  browserOrigOut: number;
  tunnelIn: number;
  tunnelOut: number;
  /** The wire bytes of both hops: browser wire in/out + tunnel in/out. */
  total: number;
}

/** One account x machine row of cumulative traffic. */
export interface TrafficRow extends TrafficCounters {
  accountId: number;
  accountName: string;
  machineId: string;
  machineName: string;
}

export interface TrafficAccountRollup extends TrafficCounters {
  accountId: number;
  accountName: string;
}

export interface TrafficMachineRollup extends TrafficCounters {
  machineId: string;
  machineName: string;
}

/** GET /api/v0/admin/traffic: the detail rows, the per-account and per-machine rollups, and the
 *  period aggregation (the selected period's summary, the local today/month/lifetime sums and
 *  the zero-filled 24 h/30 d trend; event-bus T7). */
export interface TrafficView extends TrafficAggregation {
  rows: TrafficRow[];
  byAccount: TrafficAccountRollup[];
  byMachine: TrafficMachineRollup[];
}
/** POST /api/v0/admin/accounts: the account, and its invitation of either method (the URL answers once, 15 minutes). */
export interface CreatedAccount {
  account: AccountView;
  invitation: { url: string; expiresAt: number; method: InvitationMethod };
}

/** POST /api/v0/admin/accounts/{name}/delete: what went with the account. */
export interface DeletedAccount {
  deleted: string;
  machinesRemoved: OwnMachine[];
  sessionsEnded: number;
}

type Method = 'GET' | 'POST' | 'DELETE';

async function request<T>(method: Method, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = { accept: 'application/json' };
  if (method !== 'GET') headers['x-drc'] = '1';
  if (body !== undefined) headers['content-type'] = 'application/json';
  const response = await fetch(path, { method, credentials: 'same-origin', headers, body: body === undefined ? undefined : JSON.stringify(body) });
  if (!response.ok) {
    let code = 'http_error';
    let message = `${response.status} ${response.statusText}`.trim();
    let retryAfterMs: number | null = null;
    try {
      const error = (await response.json()) as { error?: string; message?: string; retryAfterMs?: number };
      if (typeof error.error === 'string') code = error.error;
      if (typeof error.message === 'string') message = error.message;
      if (typeof error.retryAfterMs === 'number') retryAfterMs = error.retryAfterMs;
    } catch {
      // A non-JSON refusal keeps the status line as the message.
    }
    throw new ApiError(response.status, code, message, retryAfterMs);
  }
  if (response.status === 204) return undefined as T;
  return (await response.json()) as T;
}

export const api = {
  whoami: () => request<Whoami>('GET', '/api/v0/whoami'),
  logout: () => request<void>('POST', '/api/v0/logout'),
  /** The account and password sign-in of the web client: the Hub sets the session cookie (2026-12-03). `totp` is
   *  the 6-digit code of the account's authenticator app when two-step sign-in is on. */
  login: (account: string, password: string, keepSignedIn: boolean, totp?: string) => request<void>('POST', '/api/v0/login', { account, password, keepSignedIn, client: 'web', ...(totp ? { totp } : {}) }),
  /** The account's own password (at least 12 characters), after a single-use proof (403 proof_required until one):
   *  the account's other sessions end, this one stays. */
  changePassword: (password: string) => request<{ otherSessionsEnded: number }>('POST', '/api/v0/account/password', { password }),
  /** Two-step sign-in (RFC 6238): the state without the secret, the set-up (secret once, with its otpauth uri), the proof that turns it on, and turning it off. */
  totp: () => request<{ enabled: boolean; pending: boolean }>('GET', '/api/v0/totp'),
  totpSetup: () => request<{ secret: string; uri: string; enabled: boolean }>('POST', '/api/v0/totp/setup'),
  totpVerify: (code: string) => request<{ enabled: boolean }>('POST', '/api/v0/totp/verify', { code }),
  totpDisable: () => request<void>('POST', '/api/v0/totp/disable'),
  passkeys: () => request<Passkeys>('GET', '/api/v0/passkeys'),
  /** DELETE /api/v0/passkeys/{id} (2026-12-06: one passkey per device, and a device that is gone is removed here):
   *  after a single-use proof (403 proof_required until one). 404 not_found for a passkey of another account; 409
   *  passkey_last while it is the last way to sign in. */
  passkeyRemove: (id: number) => request<void>('DELETE', `/api/v0/passkeys/${id}`),
  /** GET /api/v0/account/sessions (2026-12-16): the account's live sessions, for it to tell them apart and to end one. */
  sessions: () => request<Sessions>('GET', '/api/v0/account/sessions'),
  /** DELETE /api/v0/account/sessions/{id} (2026-12-16): end another live session of the account at once, with no proof
   *  (it ends access and hands out nothing). 404 not_found for any other id; 409 current_session for this browser's
   *  own session (signing out is its way out). */
  sessionEnd: (id: string) => request<void>('DELETE', `/api/v0/account/sessions/${id}`),
  /** DELETE /api/v0/account/sessions (2026-12-16, later the same day): end every other live session of the account at
   *  once, this browser's staying; `{ ended }` counts them. No proof, as the end by its id. */
  sessionsEndOthers: () => request<{ ended: number }>('DELETE', '/api/v0/account/sessions'),
  invitation: (account: string) => request<Invitation>('POST', '/api/v0/invitations', { account }),
  /** POST /api/v0/invitation (no cookie): what an opened link is for. The Hub is the source of truth: the link's fragment
   *  carries no method, and the token goes in the body, never in a query string (a proxy's access log keeps those). 403
   *  invitation_invalid when unknown, used or expired, and for an unknown or disabled account too. */
  invitationMethod: (account: string, invitation: string) => request<{ method: InvitationMethod; expiresAt: number }>('POST', '/api/v0/invitation', { account, invitation }),
  /** POST /api/v0/invitation/password (no cookie): the password a password link lets the person set (at least 12
   *  characters). It replaces the account's old one and ends its other sessions. 400 invalid_request under the rule;
   *  403 invitation_invalid, also when the link is a passkey one or the account is unknown or disabled. */
  invitationPassword: (account: string, invitation: string, password: string) => request<void>('POST', '/api/v0/invitation/password', { account, invitation, password }),
  /** The sign-in challenge (no cookie needed): the body is what navigator.credentials.get takes (its publicKey). */
  webauthnOptions: () => request<{ publicKey: Record<string, unknown> }>('GET', '/api/v0/webauthn/options'),
  webauthnVerify: (credential: unknown, keepSignedIn: boolean) => request<void>('POST', '/api/v0/webauthn/verify', { credential, keepSignedIn }),
  /** Creation options for a passkey of an account holding a live invitation. */
  registerOptions: (account: string, invitation: string) => request<{ publicKey: Record<string, unknown> }>('POST', '/api/v0/webauthn/register/options', { account, invitation }),
  register: (account: string, invitation: string, name: string, credential: unknown) => request<void>('POST', '/api/v0/webauthn/register', { account, invitation, name, credential }),
  /** The administrator's accounts (403 admin_required for a member). Every change needs a single-use proof (403
   *  proof_required until one), asked after the request is known to be acceptable; the administrator's own account
   *  is changed on Sign-in security (409 own_account), and the last administrator stays (409 last_admin). */
  adminAccounts: () => request<AdminAccounts>('GET', '/api/v0/admin/accounts'),
  /** `invitation` names the link the new account gets; without it the Hub chooses (a password where it has no passkeys, else a
   *  passkey; an explicit passkey where it has none is 503 passkeys_unavailable). `password` is optional beside either link. */
  adminCreate: (account: string, password?: string, invitation?: InvitationMethod) => request<CreatedAccount>('POST', '/api/v0/admin/accounts', { account, ...(password ? { password } : {}), ...(invitation ? { invitation } : {}) }),
  adminPassword: (name: string, password: string) => request<{ account: AccountView }>('POST', `/api/v0/admin/accounts/${encodeURIComponent(name)}/password`, { password }),
  adminResetSecondFactor: (name: string) => request<{ account: AccountView }>('POST', `/api/v0/admin/accounts/${encodeURIComponent(name)}/second-factor/reset`, {}),
  /** A new link for an existing account, by its method (the same default). A password link sets a new password: it
   *  replaces the old one and ends the account's other sessions. */
  adminInvitation: (name: string, method?: InvitationMethod) => request<Invitation>('POST', `/api/v0/admin/accounts/${encodeURIComponent(name)}/invitation`, { ...(method ? { method } : {}) }),
  adminSetAdmin: (name: string, admin: boolean) => request<{ account: AccountView }>('POST', `/api/v0/admin/accounts/${encodeURIComponent(name)}/admin`, { admin }),
  /** Disable the account (its sign-ins and live invitations end) or enable it again. */
  adminSetDisabled: (name: string, disabled: boolean) => request<{ account: AccountView }>('POST', `/api/v0/admin/accounts/${encodeURIComponent(name)}/disabled`, { disabled }),
  adminDelete: (name: string) => request<DeletedAccount>('POST', `/api/v0/admin/accounts/${encodeURIComponent(name)}/delete`, {}),
  /** The Hub's audit trail, newest first (2026-12-06): every record, narrowed by group, account or machine, for an
   *  administrator (403 admin_required for a member); `before` is the previous page's `next`. */
  adminActivity: (params: { kind?: ActivityGroup | null; account?: number | null; machine?: string | null; before?: number | null; limit?: number }) =>
    request<ActivityPage>('GET', '/api/v0/admin/activity' + activityQuery(params)),
  /** The cumulative per-account x machine traffic totals (admin only), with per-account and per-machine rollups
   *  and the period aggregation; period today|month|all, tzOffset minutes east of UTC. */
  adminTraffic: (params: TrafficQueryParams = {}) => request<TrafficView>('GET', '/api/v0/admin/traffic' + trafficQuery(params)),
  /** The account's own records: what it did, what was done to it, and the connections of the machines it may open. */
  ownActivity: (params: { before?: number | null; limit?: number }) => request<ActivityPage>('GET', '/api/v0/account/activity' + activityQuery(params)),
  /** The machines this account may open through the Hub. */
  machines: () => request<Machines>('GET', '/api/v0/machines'),
  /** The account's OWN traffic (member, locked_session): the period aggregation plus own per-machine rows. */
  accountTraffic: (params: TrafficQueryParams = {}) => request<AccountTrafficView>('GET', '/api/v0/account/traffic' + trafficQuery(params)),
  /** A join ticket for a machine (15 minutes, one use); the lifetime defaults to 90 days. There is no level: the
   *  Hub ignores one if it is sent (owner decision of 2026-12-03). */
  machinesJoin: (body: { name?: string; days?: MachineDays }) => request<JoinTicket>('POST', '/api/v0/machines/join', body),
  /** The answer to a joined machine (owner rule of 2026-12-03 21:10): confirm after comparing the code, or reject.
   *  The Add page names the ticket it issued; a pending row of the list names the machine. 403 match_code_wrong
   *  and 409 join_expired are the refusals the pages put in words. */
  joinConfirm: (body: { ticket?: string; machineId?: string; matchCode: string }) => request<unknown>('POST', '/api/v0/machines/join/confirm', body),
  joinReject: (body: { ticket?: string; machineId?: string }) => request<unknown>('POST', '/api/v0/machines/join/reject', body),
  /** Renewing an expired grant (after a fresh proof) and revoking a grant (after one) by the machine's id. */
  machineRenew: (id: string, days: MachineDays) => request<unknown>('POST', `/api/v0/machines/${encodeURIComponent(id)}/renew`, { days }),
  grantRevoke: (id: string) => request<unknown>('POST', `/api/v0/machines/${encodeURIComponent(id)}/grant/revoke`, {}),
  /** The ask before the navigation: 204 says the navigation would be handed the page. The ask itself gets no ticket
   *  and takes no proof; the navigation that follows does both. Anything else is its refusal as JSON, 403
   *  proof_required among them, which the page answers with ProveDialog before navigating. */
  enter: async (enterUrl: string): Promise<void> => {
    const response = await fetch(enterUrl, { method: 'GET', credentials: 'same-origin', redirect: 'manual', headers: { accept: 'application/json' } });
    if (response.status === 204) return;
    let code = 'http_error';
    let message = `${response.status} ${response.statusText}`.trim();
    try {
      const error = (await response.json()) as { error?: string; message?: string };
      if (typeof error.error === 'string') code = error.error;
      if (typeof error.message === 'string') message = error.message;
    } catch {
      // A non-JSON answer keeps the status line as the message.
    }
    throw new ApiError(response.status, code, message, null);
  },
  /** A fresh proof of the second factor (owner rule of 2026-12-03 20:05): the authenticator app's code, or a passkey
   *  assertion over the challenge of proveOptions (the conversions of the sign-in, webauthn.ts). `remember` asks
   *  the Hub to trust this device for seven days instead of one use (owner decision of 2026-12-16). */
  proveOptions: () => request<{ publicKey: Record<string, unknown> }>('GET', '/api/v0/prove/options'),
  proveWithCode: (code: string, remember: boolean) => request<Proof>('POST', '/api/v0/prove', { code, ...(remember ? { remember: true } : {}) }),
  proveWithPasskey: (assertion: unknown, remember: boolean) => request<Proof>('POST', '/api/v0/prove', { assertion, ...(remember ? { remember: true } : {}) }),
};
