// The Add page: a one-time join link and its confirmation (src/pages/AddMachine.tsx), the prove dialog
// (src/pages/ProveDialog.tsx) and the selector of how long a grant lasts (src/pages/LifetimeField.tsx).
export const add = {
  title: 'Add a machine',
  intro: 'A one-time link for the Remote Computer plugin on that machine.',
  /** The page a browser that opened a join link gets (PluginLinkPage): the link is for the plugin. */
  link_title: 'This link is for the plugin',
  link_body: 'On the machine, open DSH → Remote Computer and paste this whole link there.',
  link_hint: "Once it has joined, the plugin shows a matching code; confirm the machine on the Hub's add-machine page only if it shows the same code.",
  /** The heading of the link's card. */
  join_link: 'Join link',
  /** A machine's name before it has one, and the heading of the form that starts a link. */
  the_machine: 'The machine',
  confirmed: '{machine} is confirmed. Its grant lasts {lifetime}.',
  go_to_machines: 'Go to Machines',
  create_another: 'Create another link',
  rejected: 'The join was rejected. The machine is not on this account.',
  link_intro: 'One use, expires in 15 minutes (at {time}); the grant lasts {lifetime}. Paste it into the Remote Computer plugin on that machine.',
  copy: 'Copy',
  copied: 'Copied to the clipboard.',
  copy_failed: 'The link is selected: copy it with Ctrl+C.',
  matching_code: 'Matching code',
  code_hint: 'Of this link and the machine that took it — the plugin on your machine must show the same code.',
  code_allowlist: 'The machine that took this link is no longer on the device allowlist: reject the join.',
  code_wait: 'It appears here once a machine has joined with this link; the plugin shows it too.',
  joined: '{machine} joined. Confirm only if the plugin on your machine shows the same code.',
  /** The link ran out before a machine joined (the page's own clock, not the Hub's answer). */
  link_expired: 'The 15 minutes are over; create a new link.',
  name_label: 'Name (optional)',
  name_placeholder: 'Laptop',
  creating: 'Creating…',
  create: 'Create a join link',
  /** How long a grant lasts: the selector's label, its choices (by the values of src/api's LIFETIMES), and the
   *  words a sentence uses for the one that never ends. */
  lifetime_label: 'The grant lasts',
  lifetime_7: '7 days',
  lifetime_30: '30 days',
  lifetime_90: '90 days',
  lifetime_365: '365 days',
  lifetime_never: 'Never',
  lifetime_never_inline: 'never',
  /** The prove dialog (src/pages/ProveDialog.tsx). */
  prove_title: 'Confirm it’s you',
  close: 'Close',
  prove_intro: '{subject} needs a fresh second factor.',
  code_label: 'The 6-digit code your authenticator app shows',
  code_placeholder: '6 digits',
  passkey_waiting: 'Waiting for the passkey…',
  passkey_use: 'Use a passkey',
  no_factor: 'This account has no second factor yet.',
  remember: 'Trust this device for 7 days: don’t ask again when opening machines',
  cancel: 'Cancel',
  checking: 'Checking…',
  confirm_code: 'Confirm with the code',
  /** The Hub's refusals of a proof in the dialog's own words; other codes keep the Hub's message. */
  code_wrong: 'That code is wrong or was already used.',
  totp_off: 'The authenticator app is off for this account; use a passkey.',
  no_passkey: 'This account has no passkey; use a code.',
  passkey_failed: 'The passkey did not verify; try again or use a code.',
  /** Thrown when the browser answers a passkey request with something else; webauthnProblem shows it. */
  no_passkey_returned: 'The browser returned no passkey.',
} as const;
