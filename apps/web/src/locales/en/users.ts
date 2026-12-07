// The Users page (src/pages/Users.tsx).
export const users = {
  /** The line under the title. */
  intro: 'The accounts of this Hub. Change your own on Sign-in security.',
  cancel: 'Cancel',
  /** The page's action: the new-account form opens and closes. */
  create_account: 'Create an account',
  new_account: 'New account',
  account_name: 'Account name',
  /** The new account's invitation link by what it lets the person do: the choice of the form where the Hub has passkeys
   *  (where it has none the link sets a password, and the hint says why). */
  invitation_method: 'The invitation link lets the person',
  method_passkey: 'register a passkey',
  method_password: 'set a password',
  /** The password field of the new account, optional beside either link: a password link lets the person set it, and a
   *  passkey signs in without one. */
  password_optional: 'Password (optional)',
  create_hint_passkeys: 'The account gets a passkey invitation link (one use, 15 minutes). A password lets it sign in without one; at least 12 characters.',
  create_hint_password_link: 'The account gets an invitation link (one use, 15 minutes) for setting its own password. A password set here lets it sign in at once, until the link replaces it; at least 12 characters.',
  create_hint_no_passkeys: 'This Hub has no passkeys (it is reached at an IP address), so the account gets an invitation link (one use, 15 minutes) for setting its password, then sets up an authenticator app. A password set here lets it sign in at once, until the link replaces it; at least 12 characters.',
  creating: 'Creating…',
  create_the_account: 'Create the account',
  /** The invitation link the page has just issued: what the person does at it, by the link's method (a password link of an
   *  existing account replaces its password). */
  invitation_title: 'Invitation link for {account}',
  invitation_text: 'Shown here only once: pass it by hand. It registers a passkey for {account} and expires {when}.',
  invitation_text_password: 'Shown here only once: pass it by hand. {account} sets its password at the link. It works once and expires {when}; afterwards the account signs in and sets up a second factor.',
  invitation_text_password_existing: 'Shown here only once: pass it by hand. {account} sets a new password at the link: it replaces the old one and ends the account’s other sessions. The link works once and expires {when}.',
  accounts_title: 'Accounts',
  /** An account row's metadata, joined with " · ": its role, its second factor, its password, its lock, its state and the machines only it reaches. */
  role_administrator: 'administrator',
  role_member: 'member',
  factor_app: 'authenticator app',
  factor_both: 'authenticator app · {passkeys}',
  factor_passkeys_one: '{count} passkey',
  factor_passkeys_other: '{count} passkeys',
  factor_none: 'no second factor yet',
  no_password: 'no password',
  locked_until: 'locked until {when}',
  state_disabled: 'disabled',
  machines_only_one: '{count} machine only it reaches',
  machines_only_other: '{count} machines only it reaches',
  /** After the name of the administrator's own row. */
  you_suffix: ' (you)',
  /** Between the names of the machines a deleted account alone reached. */
  list_separator: ', ',
  /** The row actions on another account. */
  set_password: 'Set password',
  reset_second_factor: 'Reset second factor',
  /** A new invitation link for the account, by what it lets the person do. */
  invitation_link_passkey: 'Passkey link',
  invitation_link_password: 'Password link',
  make_member: 'Make member',
  make_administrator: 'Make administrator',
  disable: 'Disable',
  enable: 'Enable',
  delete: 'Delete',
  /** The inline form that sets another account's password. */
  new_password_of: 'New password of {name}',
  new_password_of_hint: 'New password of {name} (at least {count} characters)',
  saving: 'Saving…',
  /** The question a delete asks, with the machines that go with the account. */
  delete_confirm: 'Delete {name}?',
  delete_text: 'Its sign-ins end. Machines other accounts can open stay.',
  delete_text_machines: 'Its sign-ins end; these machines go with it: {machines}. Machines other accounts can open stay.',
  deleting: 'Deleting…',
  /** The two rules of the new-account form, checked here before a request is sent. */
  name_rule: 'A name is 1-64 letters, digits, ".", "_" or "-", starting with a letter or digit.',
  password_min: 'A password has at least {count} characters.',
  /** What the proof dialog says each action is (a verb phrase the dialog completes). */
  subject_create: 'Creating the account {account}',
  subject_password: 'Setting the password of {name}',
  subject_reset: 'Resetting the second factor of {name}',
  subject_invite_passkey: 'Creating a passkey link for {name}',
  subject_invite_password: 'Creating a password link for {name}',
  subject_make_admin: 'Making {name} an administrator',
  subject_make_member: 'Making {name} a member',
  subject_disable: 'Disabling the account {name}',
  subject_enable: 'Enabling the account {name}',
  subject_delete: 'Deleting the account {name}',
  /** What the page says after a change went through. */
  notice_created_invite: 'The account {account} is created. Pass it the invitation link below to register a passkey.',
  notice_created_invite_or_password: 'The account {account} is created. Pass it the invitation link below to register a passkey, or the password you set.',
  notice_created_password_link: 'The account {account} is created. Pass it the invitation link below to set its password.',
  notice_created_password_link_or_password: 'The account {account} is created. Pass it the invitation link below to set its password, or the password you set.',
  notice_password_set: 'The password of {name} is set; its sign-ins ended.',
  notice_reset: 'The second factor of {name} is reset: its authenticator app is off, its passkeys are deleted and its sign-ins ended. It sets up a new one at its next sign-in.',
  notice_invite: 'An invitation link for {name} is below.',
  notice_admin: '{name} is an administrator.',
  notice_member: '{name} is a member.',
  notice_disabled: '{name} is disabled: its sign-ins and open invitation links ended, and it cannot sign in until it is enabled again.',
  notice_enabled: '{name} is enabled: it can sign in again.',
  notice_deleted: 'The account {account} is deleted.',
  notice_deleted_machines_one: 'The account {account} is deleted with {count} machine only it reached.',
  notice_deleted_machines_other: 'The account {account} is deleted with {count} machines only it reached.',
  manage: 'Manage',
  manage_account: 'Manage {name}',
} as const;
