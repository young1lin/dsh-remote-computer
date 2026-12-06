// The reason a machine's page sent the browser back to the machine list (Q8 of the 2026-12-04 flow
// review): the Hub answers a page navigation it refuses with 303 to /machines?machine=<id>&reason=<code>.
// Only known codes are put into words and only a well-formed machine id is shown, so a crafted link
// cannot write its own text on the Hub's page. The notice carries the key of its text and the machine's id;
// the machine list (src/pages/Machines.tsx) puts it into words in the reader's language.

import type { MessageKey, Params } from './i18n/index.ts';

/** What the machine list says about a refused navigation: the key of its text, with the machine's id as the
 *  text's `{machine}` when the text names the machine. */
export interface RefusalNotice {
  machine?: string;
  key: MessageKey;
  params?: Params;
}

const MACHINE_ID = /^[A-Za-z0-9._-]{1,64}$/;

/** The text of each reason code the Hub sends: one that names the machine, with a second form (`unnamed`) for
 *  a query whose machine id is missing or not well-formed, or one that names no machine at all. */
const TEXTS: Record<string, { named: MessageKey; unnamed?: MessageKey }> = {
  unauthenticated: { named: 'refusal.unauthenticated', unnamed: 'refusal.unauthenticated_unnamed' },
  ip_changed: { named: 'refusal.ip_changed', unnamed: 'refusal.ip_changed_unnamed' },
  bad_ticket: { named: 'refusal.bad_ticket', unnamed: 'refusal.bad_ticket_unnamed' },
  proof_required: { named: 'refusal.proof_required', unnamed: 'refusal.proof_required_unnamed' },
  access_revoked: { named: 'refusal.access_revoked', unnamed: 'refusal.access_revoked_unnamed' },
  grant_expired: { named: 'refusal.grant_expired', unnamed: 'refusal.grant_expired_unnamed' },
  forbidden: { named: 'refusal.forbidden', unnamed: 'refusal.forbidden_unnamed' },
  second_factor_required: { named: 'refusal.second_factor_required' },
  machine_offline: { named: 'refusal.machine_offline', unnamed: 'refusal.machine_offline_unnamed' },
  machine_busy: { named: 'refusal.machine_busy', unnamed: 'refusal.machine_busy_unnamed' },
  machine_timeout: { named: 'refusal.machine_timeout', unnamed: 'refusal.machine_timeout_unnamed' },
  machine_aborted: { named: 'refusal.machine_aborted', unnamed: 'refusal.machine_aborted_unnamed' },
  machine_protocol: { named: 'refusal.machine_protocol', unnamed: 'refusal.machine_protocol_unnamed' },
  store_unavailable: { named: 'refusal.store_unavailable' },
  accounts_unavailable: { named: 'refusal.store_unavailable' },
};

/** A reason code the page does not know. */
const UNKNOWN: { named: MessageKey; unnamed: MessageKey } = { named: 'refusal.unknown', unnamed: 'refusal.unknown_unnamed' };

/** The notice of a `?machine=<id>&reason=<code>` query, or null when the query names no reason. */
export function refusalNotice(search: string): RefusalNotice | null {
  const query = new URLSearchParams(search);
  const reason = query.get('reason');
  if (!reason) return null;
  const raw = query.get('machine') ?? '';
  const machine = MACHINE_ID.test(raw) ? raw : undefined;
  const text = Object.hasOwn(TEXTS, reason) ? TEXTS[reason] : UNKNOWN;
  // Without a well-formed id a text that names the machine takes its unnamed form; one that names none is the same.
  if (machine === undefined) return { key: text.unnamed ?? text.named };
  return { machine, key: text.named, params: text.unnamed === undefined ? undefined : { machine } };
}
