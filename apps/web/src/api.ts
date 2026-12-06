// The Hub's account API: same-origin fetch with the session cookie. Every mutating request
// carries the header the Hub requires of it (a cross-site form cannot, and the Hub answers no
// CORS preflight). Errors keep the Hub's code and retry hint for the page to show. The API covers
// the passkey and the account-and-password sign-in with two-step codes, the proof of a second
// factor, the account's own password, join tickets and grants, the administrator's accounts, and the
// audit trail (every record for an administrator, the account's own for everyone).

import { activityQuery, type ActivityGroup, type ActivityPage } from './activity';

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly retryAfterMs: number | null;
  constructor(status: number, code: string, message: string, retryAfterMs: number | null) {
    super(message);
    this.status = status;
    this.code = code;
    this.retryAfterMs = retryAfterMs;
  }
}

/** The Hub's answer to a caught request in words: its message, or the fallback when nothing answered. */
export function messageOf(caught: unknown): string {
  return caught instanceof ApiError ? caught.message : 'The Hub did not answer.';
}

/** The join refusals in words (owner rule of 2026-12-03 21:10); other codes keep the Hub's message. */
export function joinRefusal(caught: unknown): string {
  if (caught instanceof ApiError && caught.code === 'match_code_wrong') return 'The code does not match the one the plugin shows.';
  if (caught instanceof ApiError && caught.code === 'join_expired') return 'The 15 minutes are over; create a new link.';
  return messageOf(caught);
}

export interface Whoami {
  account: string;
  sessionExpiresAt: number;
  /** The account manages the Hub's accounts (2026-12-05): the first account is one. The Users page is its own. */
  admin: boolean;
  /** Two-step sign-in (TOTP) is on for the account: every password sign-in then asks for its 6-digit code. */
  totpEnabled: boolean;
  /** Until when a proof the account asked to remember opens machines and revokes on this device, epoch ms; null
   *  unless one is live (owner rule of 2026-12-03 20:45: the ten-minute window is opt-in, off by default, so every
   *  Open and every revoke asks for a fresh proof otherwise). */
  rememberedProofUntil: number | null;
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
export const LIFETIMES: { value: MachineDays; label: string }[] = [
  { value: 7, label: '7 days' },
  { value: 30, label: '30 days' },
  { value: 90, label: '90 days' },
  { value: 365, label: '365 days' },
  { value: null, label: 'Never' },
];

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
 *  on that machine (/add#ticket=...); the machine joins under this account (the Hub has no Rooms). It carries no
 *  code: the matching code binds the ticket and the key of the device that takes it, so it exists only once a
 *  machine has joined, on the pending row with this joinId. */
export interface JoinTicket {
  ticket: string;
  url: string;
  expiresAt: number;
  joinId: string;
}

/** POST /api/v0/prove (Hub commit f0a5163): the time of the proof, how long it opens (a minute for one use, ten
 *  minutes when the account asked to remember it on this device, which whoami.rememberedProofUntil then reports),
 *  whether it was remembered, and which factor answered. Refusals: 401 totp_wrong, 400 totp_off (the authenticator
 *  app is off: the passkey is then the only way), 409 no_passkey, 423 locked. */
export interface Proof {
  provedAt: number;
  validForMs: number;
  remember?: boolean;
  factor?: 'totp' | 'passkey';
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

/** POST /api/v0/invitations: the URL carries its token once (15 minutes). */
export interface Invitation {
  account: string;
  url: string;
  expiresAt: number;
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

/** POST /api/v0/admin/accounts: the account, and its passkey invitation (the URL answers once, 15 minutes). */
export interface CreatedAccount {
  account: AccountView;
  invitation: { url: string; expiresAt: number };
}

/** POST /api/v0/admin/accounts/{name}/delete: what went with the account. */
export interface DeletedAccount {
  deleted: string;
  machinesRemoved: OwnMachine[];
  sessionsEnded: number;
}

type Method = 'GET' | 'POST';

async function request<T>(method: Method, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = { accept: 'application/json' };
  if (method === 'POST') headers['x-drc'] = '1';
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
  invitation: (account: string) => request<Invitation>('POST', '/api/v0/invitations', { account }),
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
  adminCreate: (account: string, password?: string) => request<CreatedAccount>('POST', '/api/v0/admin/accounts', { account, ...(password ? { password } : {}) }),
  adminPassword: (name: string, password: string) => request<{ account: AccountView }>('POST', `/api/v0/admin/accounts/${encodeURIComponent(name)}/password`, { password }),
  adminResetSecondFactor: (name: string) => request<{ account: AccountView }>('POST', `/api/v0/admin/accounts/${encodeURIComponent(name)}/second-factor/reset`, {}),
  adminInvitation: (name: string) => request<Invitation>('POST', `/api/v0/admin/accounts/${encodeURIComponent(name)}/invitation`, {}),
  adminSetAdmin: (name: string, admin: boolean) => request<{ account: AccountView }>('POST', `/api/v0/admin/accounts/${encodeURIComponent(name)}/admin`, { admin }),
  /** Disable the account (its sign-ins and live invitations end) or enable it again. */
  adminSetDisabled: (name: string, disabled: boolean) => request<{ account: AccountView }>('POST', `/api/v0/admin/accounts/${encodeURIComponent(name)}/disabled`, { disabled }),
  adminDelete: (name: string) => request<DeletedAccount>('POST', `/api/v0/admin/accounts/${encodeURIComponent(name)}/delete`, {}),
  /** The Hub's audit trail, newest first (2026-12-06): every record, narrowed by group, account or machine, for an
   *  administrator (403 admin_required for a member); `before` is the previous page's `next`. */
  adminActivity: (params: { kind?: ActivityGroup | null; account?: number | null; machine?: string | null; before?: number | null; limit?: number }) =>
    request<ActivityPage>('GET', '/api/v0/admin/activity' + activityQuery(params)),
  /** The account's own records: what it did, what was done to it, and the connections of the machines it may open. */
  ownActivity: (params: { before?: number | null; limit?: number }) => request<ActivityPage>('GET', '/api/v0/account/activity' + activityQuery(params)),
  /** The machines this account may open through the Hub. */
  machines: () => request<Machines>('GET', '/api/v0/machines'),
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
   *  the Hub to keep the proof for ten minutes on this device instead of one use (owner rule of 20:45). */
  proveOptions: () => request<{ publicKey: Record<string, unknown> }>('GET', '/api/v0/prove/options'),
  proveWithCode: (code: string, remember: boolean) => request<Proof>('POST', '/api/v0/prove', { code, ...(remember ? { remember: true } : {}) }),
  proveWithPasskey: (assertion: unknown, remember: boolean) => request<Proof>('POST', '/api/v0/prove', { assertion, ...(remember ? { remember: true } : {}) }),
};
