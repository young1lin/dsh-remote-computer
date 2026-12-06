// The sign-in, registration and two-step notice pages and the app's own routes (src/pages/Login.tsx, Register.tsx, TwoStepNotice.tsx, src/App.tsx).
export const signin = {
  title: 'Sign in',
  /** Why the sign-in and registration pages refuse their own address (src/transport.ts): a key the page renders with the protocol. */
  transport_plain_http: "This page was opened over plain http from a non-local address. Sign in only on the Hub's https origin (or on localhost); nothing was sent.",
  transport_protocol: 'Unsupported protocol {protocol}.',
  /** Under a refused address: nothing was sent, and the way to the Hub. */
  ask_https: "Ask the Hub's administrator for its https address.",
  use_passkey: 'Use the passkey you registered for this Hub.',
  keep_signed_in: 'Keep me signed in (30 days)',
  waiting_authenticator: 'Waiting for the authenticator…',
  sign_in_with_passkey: 'Sign in with a passkey',
  or_password: 'Or with the account name and password the Hub’s administrator set:',
  account: 'Account',
  password: 'Password',
  authenticator_code: 'Authenticator code',
  six_digits: '6 digits',
  code_hint: 'Enter the 6-digit code your authenticator app shows for this account.',
  signing_in: 'Signing in…',
  sign_in_with_code: 'Sign in with the code',
  sign_in_with_password: 'Sign in with password',
  /** The panel note under the password form: the way in for a new reader, by whether this Hub can use passkeys. */
  new_here_passkey: "New here? Register your passkey with the invitation link the Hub's administrator gave you:",
  new_here_password: "New here? Sign in with the account name and password the Hub's administrator gave you, then set up an authenticator app.",
  /** The label of the link to the sign-in page (the registration page). */
  sign_in: 'Sign in',
  /** The registration page's title, and the link to it on the sign-in page. */
  register_passkey: 'Register a passkey',
  /** What the Hub answered to the passkey the browser made. */
  passkey_refused: 'The Hub refused this passkey. It may belong to another account or another Hub origin; sign in with the passkey you registered here.',
  challenge_unknown: 'The sign-in request expired (challenges live five minutes). Try again.',
  /** The page's own error when navigator.credentials answers anything but a PublicKeyCredential. */
  no_passkey_returned: 'The browser returned no passkey.',
  /** The registration page's own, fuller text of the Hub's invitation_invalid and passkey_exists. */
  invitation_invalid: "This invitation is not valid for that account: unknown, already used, or older than 15 minutes. Ask the Hub's administrator for a new one.",
  passkey_exists: 'A passkey with this name already exists on the account. Choose another name.',
  /** The first name of a new passkey: the browser and the platform, which the account can rename later. */
  default_passkey_name: '{browser} on {platform}',
  generic_browser: 'browser',
  this_device: 'this device',
  passkey_created: 'Passkey created',
  invitation_used_up: 'The invitation is used up. Sign in on this device with the passkey you just made.',
  invitation_intro: 'The invitation came from the Hub’s administrator (a link valid once for 15 minutes). Give this passkey a name you will recognise on the Sign-in security page.',
  invitation: 'Invitation',
  passkey_name: 'Passkey name',
  create_passkey: 'Create passkey',
  already_registered: 'Already registered?',
  /** The notice every page but Sign-in security shows while the account has no second factor (its title is shell.locked_hint). */
  notice_text: 'The Hub keeps machines and account management locked until this account has an authenticator app or a passkey.',
  notice_invitation: 'Have an invitation link from your administrator? Register a passkey with it.',
  notice_action: 'Set up a second factor',
  /** The app's own answer to a path that is none of its pages. */
  no_page: 'There is no page at {path}.',
} as const;
