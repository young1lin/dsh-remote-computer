// The reason a machine's page sent the browser back to the machine list (Q8 of the 2026-12-04 flow
// review): the Hub answers a page navigation it refuses with 303 to /machines?machine=<id>&reason=<code>.
// Only known codes are put into words and only a well-formed machine id is shown, so a crafted link
// cannot write its own text on the Hub's page.

/** What the machine list says about a refused navigation. */
export interface RefusalNotice {
  machine?: string;
  text: string;
}

const MACHINE_ID = /^[A-Za-z0-9._-]{1,64}$/;

const SENTENCES: Record<string, (machine: string) => string> = {
  unauthenticated: (m) => `The page of ${m} closed: its sign-in ended (the Hub restarted, or 12 hours passed). Open the machine again.`,
  ip_changed: (m) => `Your network address changed since you opened ${m}. Open it again from here.`,
  bad_ticket: (m) => `The link to ${m} was already used or expired. Open the machine again.`,
  proof_required: (m) => `Confirm it is you to open ${m}: press Open.`,
  access_revoked: (m) => `Your access to ${m} was revoked.`,
  grant_expired: (m) => `Your access to ${m} expired. Renew it below.`,
  forbidden: (m) => `This account has no access to ${m}.`,
  second_factor_required: () => 'Set up a second factor on Sign-in security before opening a machine.',
  machine_offline: (m) => `${capitalized(m)} is offline.`,
  machine_busy: (m) => `${capitalized(m)} is busy; try again shortly.`,
  machine_timeout: (m) => `${capitalized(m)} did not answer in time.`,
  machine_aborted: (m) => `${capitalized(m)} stopped answering the page.`,
  machine_protocol: (m) => `${capitalized(m)} sent an answer the Hub could not relay.`,
  store_unavailable: () => 'The Hub could not reach its account store; try again shortly.',
  accounts_unavailable: () => 'The Hub could not reach its account store; try again shortly.',
};

function capitalized(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/** The notice of a `?machine=<id>&reason=<code>` query, or null when the query names no reason. */
export function refusalNotice(search: string): RefusalNotice | null {
  const query = new URLSearchParams(search);
  const reason = query.get('reason');
  if (!reason) return null;
  const raw = query.get('machine') ?? '';
  const machine = MACHINE_ID.test(raw) ? raw : undefined;
  const named = machine === undefined ? 'the machine' : `the machine ${machine}`;
  const sentence = SENTENCES[reason];
  return { machine, text: sentence ? sentence(named) : `${capitalized(named)}'s page could not be opened.` };
}
