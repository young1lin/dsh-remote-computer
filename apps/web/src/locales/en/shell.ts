// The shell around every page (src/Shell.tsx): the sidebar's rows, the account and the sign-out.
export const shell = {
  nav_machines: 'Machines',
  nav_usage: 'Usage',
  nav_security: 'Sign-in security',
  nav_users: 'Users',
  nav_activity: 'Activity',
  /** The name of the product in the sidebar's navigation and the wordmark: a name, the same in every language. */
  product: 'Remote Computer',
  role_admin: 'Administrator',
  role_member: 'Member',
  sign_out: 'Sign out',
  open_navigation: 'Open navigation',
  close_navigation: 'Close navigation',
  collapse_sidebar: 'Collapse sidebar',
  expand_sidebar: 'Expand sidebar',
  resize_sidebar: 'Resize sidebar',
  /** The hint on a sidebar row that stays locked until the account has a second factor. */
  locked_hint: 'Set up a second factor first',
  loopback_badge: 'dev loopback · unencrypted',
  loopback_title: 'The connection to the Hub is not encrypted',
  /** What the app says while the Hub answers who is signed in. */
  loading: 'Loading…',
} as const;
