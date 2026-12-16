// The Sign-in security page (src/pages/Security.tsx, src/webauthn.ts).
export const security = {
  /** The page's own states while no passkey or no record is loaded, and the word for a passkey never used. */
  never: 'never',
  /** The line under the title: how the account signs in. */
  intro: 'How {account} signs in: the second factor and the password.',
  totp_title: 'Authenticator app',
  /** The status row of the authenticator app while it is on, and while it is off (by whether the account has a passkey). */
  totp_on_text: 'Every password sign-in asks for a code from the authenticator app.',
  state_on: 'on',
  state_off: 'off',
  totp_turn_off: 'Turn two-step sign-in off',
  totp_off_passkey_text: 'The password alone signs in; this account’s passkey is its second factor.',
  totp_off_locked_text: 'The Hub opens no machine until this account has a second factor. An authenticator app (Google Authenticator, Microsoft Authenticator, 1Password and the like) adds a 6-digit code to every password sign-in.',
  totp_set_up: 'Set up an authenticator app',
  qr_alt: 'QR code of the authenticator key',
  setup_step_scan: 'In the app, add an account by scanning this code (or enter the key by hand with “time based”).',
  key_label: 'Key:',
  code_label: 'The 6-digit code the app shows',
  six_digits: '6 digits',
  checking: 'Checking…',
  confirm_code: 'Confirm the code',
  /** What the page says after the authenticator app was turned on or off. */
  notice_totp_on: 'Two-step sign-in is on: the next password sign-in asks for a code.',
  notice_totp_off: 'Two-step sign-in is off: the password alone signs in again.',
  /** Removing a passkey (2026-12-06): one per device, and a device that is gone is removed here. */
  remove_passkey: 'Remove',
  remove_passkey_named: 'Remove the passkey {name}',
  notice_passkey_removed: 'The passkey {name} is removed.',
  passkeys_title: 'Passkeys',
  /** On an IP origin the Hub has no passkeys: the reason and the way to turn them on. */
  passkeys_off_ip: 'Passkeys are off on this Hub: it is reached at an IP address ({host}), and browsers create a passkey for a domain name only.',
  passkeys_off_hint: 'Serve the Hub at a domain name over https (a subdomain such as hub.example.com is enough) and set it as the Hub’s public origin: passkeys then turn on here. Until then the authenticator app above is the second factor.',
  passkeys_locked_hint: 'Have an invitation link from your administrator? Open it on this device to register a passkey; it is a second factor too.',
  no_passkeys: 'No passkey can sign in here yet.',
  /** A passkey row's metadata under its name. */
  passkey_meta: '{algorithm} · added {added} · last used {used}',
  invitation_row_text: 'An invitation link registers a passkey on another device: one use, within 15 minutes.',
  create_invitation: 'Create invitation link',
  invitation_shown_once: 'Shown here only once: pass it by hand. It expires {when}.',
  password_title: 'Password',
  password_hint: 'At least {count} characters. Your other sign-ins end when it changes; this one stays.',
  new_password: 'New password',
  repeat_password: 'The same password again',
  /** The two rules of the password field, checked here before a proof is asked. */
  password_min: 'At least {count} characters.',
  passwords_differ: 'The two passwords differ.',
  saving: 'Saving…',
  change_password: 'Change password',
  /** What the page says after the password changed: by whether other sign-ins ended. */
  notice_password_changed: 'Your password is changed.',
  notice_password_changed_others_one: 'Your password is changed. {count} other sign-in ended; this one stays.',
  notice_password_changed_others_other: 'Your password is changed. {count} other sign-ins ended; this one stays.',
  /** What the proof dialog says each action is (a verb phrase the dialog completes). */
  subject_totp_setup: 'Adding an authenticator app',
  subject_totp_off: 'Turning two-step sign-in off',
  subject_invite: 'Creating an invitation link',
  subject_password: 'Changing your password',
  subject_passkey_remove: 'Removing a passkey',
  /** Why this page cannot offer passkeys (src/webauthn.ts, passkeySupport), in the order it asks. */
  support_ip_literal: 'Passkeys need the Hub opened by name, not by IP address: this page is at {host}, and browsers refuse an IP address as a WebAuthn relying party id. Open the Hub at http://localhost:<port> (or its https name) instead.',
  support_insecure: 'Passkeys need a secure context. Open the Hub over https (http://localhost also counts on a developer machine).',
  support_not_secure_context: 'This page is not a secure context for the browser, so it cannot use passkeys. Open the Hub over https or on http://localhost.',
  support_no_webauthn: 'This browser does not support WebAuthn passkeys (no PublicKeyCredential). Use a current Chrome, Edge, Firefox or Safari.',
  /** The browser’s WebAuthn refusals in words (src/webauthn.ts, webauthnProblem); {message} is the browser’s own. */
  problem_not_allowed: 'The passkey was not used: cancelled, timed out, or refused by the authenticator. Try again and confirm the prompt.',
  problem_security: 'The browser refused the request for this origin ({message}). The Hub must be opened by name (http://localhost:<port> or https), not by IP address.',
  problem_invalid_state: 'This passkey already exists here (the Hub excludes registered passkeys). Sign in with it instead.',
  problem_not_supported: 'This authenticator cannot make the kind of passkey the Hub asks for (a resident passkey with user verification). Use a built-in authenticator (Touch ID, Windows Hello, a phone) or a security key that supports them.',
  problem_aborted: 'The request was superseded by another one. Try again.',
  problem_unexpected: 'The browser could not use a passkey: {message}',
  problem_unknown: 'The browser could not use a passkey.',
  /** The Sessions card (2026-12-16): every live sign-in of the account, and the end of another one. */
  sessions_title: 'Signed-in sessions',
  sessions_text: 'Every browser that is signed in as you, with the address it signed in from, the latest one it was used from and when. End any you do not know; this one you end by signing out.',
  sessions_none: 'No session is signed in but this page’s, which could not be read.',
  sessions_unknown_device: 'Unknown browser',
  sessions_unknown_address: 'unknown address',
  /** The badge of the asking session's row ("device" is a machine's key on this Hub: owner decision of 2026-12-05). */
  sessions_this_device: 'this session',
  /** Until when the device of a session is trusted (the proof dialog's box). */
  sessions_trusted: 'trusted until {until}',
  /** Named before the times when a session's latest address differs from the one it signed in from. */
  session_signed_in_from: ' (signed in from {origin})',
  session_meta: '{ip}{from} · signed in {signedIn} · last active {used}',
  /** The end of another session's row (it is not the shell's sign-out, which ends this browser's own). */
  sessions_end: 'End session',
  /** The current session's own row: ending it is signing out. */
  sessions_end_self: 'Sign out',
  /** The one button for the rest of them, with its sentence and what it says when there is none. */
  sessions_end_all: 'End all others',
  sessions_end_all_text: 'End every other signed-in browser at once ({count}); this one stays.',
  sessions_only_this: 'No other browser is signed in as you.',
  notice_session_ended: 'The session of {device} is ended: that browser is signed out.',
  notice_sessions_ended: 'Other sessions ended: {count}. Those browsers are signed out.',
} as const;
