// The Machines page and a machine's own page (src/pages/Machines.tsx, TunnelMachines.tsx).
export const machines = {
  title: 'Machines',
  intro: 'The machines {account} can open through the Hub.',
  /** What the prove dialog is open for on this page, each with the machine's name. */
  subject_open: 'Opening {name}',
  subject_revoke: 'Revoking {name}’s grant',
  subject_renew: 'Renewing {name}’s grant',
  heading: 'Open a machine’s DSH through the Hub',
  empty: 'This account has no machine yet.',
  empty_hint: 'Add a machine to create a one-time link, then paste it into the Remote Computer plugin on that machine.',
  /** A row's grant: when it ends, or that it does not. */
  expires_on: 'expires {when}',
  never_expires: 'never expires',
  /** A pending row's code to compare, or why it has none. */
  code: 'code {code}',
  no_code: 'no code: its device key is no longer allowed',
  /** A row's state (owner rules of 2026-12-03 20:45 and 21:10). */
  state_pending: 'Waiting for your confirmation',
  state_expired: 'Expired',
  state_offline: 'Offline',
  state_ready: 'Ready',
  state_needs_code: 'Needs a code',
  /** The answer to a machine that just joined; the Add page's buttons say the same. */
  confirm: 'Confirm',
  reject: 'Reject',
  /** The first Open's choice of where the machine page lands (owner decision of 2026-12-09). */
  open_mode_title: 'Opening {name}',
  open_mode_intro: 'Where should the machine page open? Remembered, your choice becomes the default (Settings can change it); otherwise it serves this open only.',
  open_mode_same: 'Continue in this tab',
  open_mode_new: 'Open a new tab',
  open_mode_remember: 'Remember my choice',
  opening: 'Opening…',
  open: 'Open',
  renew: 'Renew',
  revoke: 'Revoke',
} as const;
