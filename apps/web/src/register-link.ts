// The invitation link of the registration page (src/pages/Register.tsx): /register#invitation=<token>&account=<name>.
// The fragment stays in the browser (it never travels with a request), and the link looks the same whether it
// registers a passkey or sets a password: the Hub says which it is (POST /api/v0/invitation, src/api.ts). Free of
// the window, so a test may read a link apart from a browser.

/** What the address of the registration page carries. */
export interface RegisterLink {
  /** The account of the link; empty when the address names none (the form's field then starts empty). */
  account: string;
  /** The invitation token of the link; empty when the address names none. */
  invitation: string;
  /** The address holds both: the page was opened with a whole link, which it asks the Hub about at once. */
  whole: boolean;
}

/** The account and the invitation of the page's fragment (#invitation=<token>&account=<name>), in either order, each
 *  decoded as an address decodes its query. A value the address lacks, or names empty, is empty; the link is a whole
 *  one only when both are there. */
export function registerLink(hash: string): RegisterLink {
  const fragment = new URLSearchParams(hash.replace(/^#/, ''));
  const account = fragment.get('account') ?? '';
  const invitation = fragment.get('invitation') ?? '';
  return { account, invitation, whole: account.length > 0 && invitation.length > 0 };
}
