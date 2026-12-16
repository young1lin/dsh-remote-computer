// Why the Hub sent the browser back from a machine's page (src/refusal.ts): one text per reason code the
// Hub sends with its 303 to /machines?machine=<id>&reason=<code>. A text that names the machine has a second
// form, `_unnamed`, for a query whose machine id is missing or not well-formed.
export const refusal = {
  unauthenticated: 'The page of the machine {machine} closed: its sign-in or the device\'s trust ended (the Hub restarted, or the time was up). Open the machine again.',
  unauthenticated_unnamed: 'The page of the machine closed: its sign-in or the device\'s trust ended (the Hub restarted, or the time was up). Open the machine again.',
  ip_changed: 'Your network address changed since you opened the machine {machine}. Open it again from here.',
  ip_changed_unnamed: 'Your network address changed since you opened the machine. Open it again from here.',
  bad_ticket: 'The link to the machine {machine} was already used or expired. Open the machine again.',
  bad_ticket_unnamed: 'The link to the machine was already used or expired. Open the machine again.',
  proof_required: 'Confirm it is you to open the machine {machine}: press Open.',
  proof_required_unnamed: 'Confirm it is you to open the machine: press Open.',
  access_revoked: 'Your access to the machine {machine} was revoked.',
  access_revoked_unnamed: 'Your access to the machine was revoked.',
  grant_expired: 'Your access to the machine {machine} expired. Renew it below.',
  grant_expired_unnamed: 'Your access to the machine expired. Renew it below.',
  forbidden: 'This account has no access to the machine {machine}.',
  forbidden_unnamed: 'This account has no access to the machine.',
  second_factor_required: 'Set up a second factor on Sign-in security before opening a machine.',
  machine_offline: 'The machine {machine} is offline.',
  machine_offline_unnamed: 'The machine is offline.',
  machine_busy: 'The machine {machine} is busy; try again shortly.',
  machine_busy_unnamed: 'The machine is busy; try again shortly.',
  machine_timeout: 'The machine {machine} did not answer in time.',
  machine_timeout_unnamed: 'The machine did not answer in time.',
  machine_aborted: 'The machine {machine} stopped answering the page.',
  machine_aborted_unnamed: 'The machine stopped answering the page.',
  machine_protocol: 'The machine {machine} sent an answer the Hub could not relay.',
  machine_protocol_unnamed: 'The machine sent an answer the Hub could not relay.',
  /** The two codes store_unavailable and accounts_unavailable say the same thing. */
  store_unavailable: 'The Hub could not reach its account store; try again shortly.',
  /** A reason code the page does not know. */
  unknown: "The machine {machine}'s page could not be opened.",
  unknown_unnamed: "The machine's page could not be opened.",
} as const;
