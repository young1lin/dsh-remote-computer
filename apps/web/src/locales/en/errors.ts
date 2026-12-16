// What the Hub's refusal of a request says, by the Hub's code (crates/hub/src: AccountError::code and the
// api_error calls of router.rs). src/i18n/api-message.ts shows one of these for its code and the Hub's own English
// message for any other code. A text that names the Hub's English message keeps its meaning, not its wording.
export const errors = {
  /** The request never reached the Hub, or the Hub sent nothing usable. */
  no_answer: 'The Hub did not answer.',
  bad_credentials: 'Account or password wrong',
  locked: 'Locked; try again in {minutes} minutes',
  rate_limited: 'Too many sign-in attempts; try again in a minute',
  busy: 'The Hub is verifying other sign-ins; try again shortly',
  account_disabled: 'This account is disabled',
  accounts_unavailable: 'Accounts need PostgreSQL (DRC_PG_URL); this Hub runs in memory',
  account_exists: 'An account with this name exists',
  account_not_found: 'No such account',
  last_admin: "This is the Hub's last administrator: make another account one first",
  admin_required: 'Only an administrator manages accounts',
  own_account: 'Change your own account on Sign-in security; another administrator manages it here',
  not_your_account: 'An invitation can be issued for the signed-in account only',
  totp_required: 'Enter the code of your authenticator app',
  totp_wrong: 'The authenticator code is wrong or was already used',
  totp_off: 'Two-step sign-in with an authenticator app is off for this account; prove with a passkey instead',
  totp_enabled: 'Two-step sign-in is on; disable it before setting a new secret',
  second_factor_required: 'Turn on two-step sign-in or register a passkey first (Sign-in security); machines and account management stay locked until then',
  invitation_invalid: 'The invitation is unknown, used, expired or issued for another account',
  passkey_exists: 'A passkey with this credential or name exists for the account',
  no_passkey: 'This account has no passkey; enter an authenticator code instead',
  /** Both reasons the Hub has no passkeys (the Hub's own message says the same): no PostgreSQL behind it, or an origin that is an IP address. */
  passkeys_unavailable: 'Passkeys are off on this Hub: it runs without PostgreSQL (DRC_PG_URL), or it is reached at an IP address, which browsers refuse for passkeys',
  body_too_large: 'The request is larger than the Hub accepts',
  machine_not_found: 'No such machine, or this account holds no access to it',
  access_revoked: "This account's access to the machine was revoked: the machine has to join again",
  forbidden: 'This account may not do that',
  passkey_last: 'This is the last way to sign in. Register another passkey, or turn the authenticator app on with your password, before removing it.',
  join_not_found: 'No pending join of this account for that link or machine',
  join_not_taken: 'No machine has joined with this link yet',
  join_confirmed: 'This join was confirmed already',
  join_expired: 'The 15 minutes after the machine joined are over: reject it and issue a new link',
  match_code_wrong: 'The code is not the one the machine shows',
  /** The two join refusals the owner put into words (2026-12-03 21:10): the Add page shows these, not the Hub's. */
  join_code_mismatch: 'The code does not match the one the plugin shows.',
  join_time_over: 'The 15 minutes are over; create a new link.',
  /** The Sessions card (2026-12-16): ending another session. */
  not_found: 'Not found, or already gone',
  current_session: 'This is the current session: sign out to end it',
} as const;
