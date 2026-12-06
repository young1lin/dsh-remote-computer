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
  new_here_password: "New here? Open the invitation link the Hub's administrator gave you and set your password, or sign in with the password you were given. Then set up an authenticator app.",
  /** The label of the link to the sign-in page (the registration page). */
  sign_in: 'Sign in',
  /** The registration page's title for a passkey link, and the name of the sign-in page's link to it. */
  register_passkey: 'Register a passkey',
  /** The registration page's title until the Hub said what the link is for, and for an invitation typed by hand
   *  (the link looks the same for a passkey and for a password, so the Hub says which it is). */
  accept_invitation: 'Accept an invitation',
  /** What the page says while the Hub is asked what a link is for, and the way to ask again when it did not answer. */
  checking_invitation: 'Checking the invitation…',
  try_again: 'Try again',
  /** The form that takes an account and an invitation typed by hand: its one action asks the Hub what the link is for. */
  invitation_form_intro: 'The invitation came from the Hub’s administrator (a link valid once for 15 minutes). Enter the account and the invitation of the link you were given.',
  continue: 'Continue',
  /** A password link: the page's title, what it says over its two password fields (the fields keep the Sign-in security
   *  page's words), its action, and its done state, which offers the sign-in page. */
  register_password: 'Set your password',
  set_password_intro: 'The invitation came from the Hub’s administrator and works once. Choose the password {account} signs in with (at least {count} characters).',
  set_password: 'Set password',
  password_created: 'Password set',
  password_used_up: 'The invitation is used up. Sign in with the password you just set, then set up a second factor.',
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
