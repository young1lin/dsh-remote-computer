import { HubLink } from '../navigation';
import { useEffect, useState, type FormEvent } from 'react';
import { api, ApiError, messageOf, type InvitationMethod } from '../api';
import { registerLink } from '../register-link';
import { credentialJson, creationOptions, passkeySupport, webauthnProblem } from '../webauthn';
import { useT, type Translate } from '../i18n';
import type { Transport } from '../transport';
import { Brand, LoopbackBadge } from '../Shell';
import { Preferences } from '../Preferences';

// The registration page: an invitation (the administrator's Users page, the account's own
// Sign-in security page, or `account add` on the Hub's command line) is a one-time link
// /register#invitation=<token>&account=<name>; the fragment stays in the browser (it never
// travels with a request). The link looks the same whether it registers a passkey or sets a password (2026-12-06: the
// person who invites chooses; a Hub reached at an IP address has no passkeys), so the Hub says which it is
// (POST /api/v0/invitation): the page asks at once when opened with a whole link, and on Continue when the account and
// the invitation were typed by hand. A passkey link is the passkey form: the Hub's creation options become
// navigator.credentials.create, and the new credential goes back under a name the Sign-in
// security page shows. A password link is a form that sets the account's password (it replaces the old one and ends
// the account's other sessions), then the way to the sign-in page. The invitation is single-use and lives 15 minutes.
// The page is the shell's dialog card (DSH ui-primitives Modal.module.css .dialog) centred on the base surface, the
// wordmark above. Every text is a key of the `signin` texts (src/locales), beside the words of the two password fields
// and their rules, which are the Sign-in security page's (`security`).

/** The Hub's minimum, checked here too so a short password does not cost a request. */
const MIN_PASSWORD_CHARS = 12;

/** The Hub's refusal in words: the page's own for the two passkey cases, messageOf's for every other code (the app's
 *  text for the codes it has words for, the Hub's own message for the rest, the password rule's among them). What is not
 *  the Hub's answer is the browser's passkey problem on the passkey path, and no answer at all on the others. */
function refusal(caught: unknown, way: 'passkey' | 'hub', t: Translate): string {
  if (caught instanceof ApiError) {
    switch (caught.code) {
      case 'invitation_invalid':
        return t('signin.invitation_invalid');
      case 'passkey_exists':
        return t('signin.passkey_exists');
      default:
        // Any other code as messageOf puts it: the app's text for the ones it knows (passkeys_unavailable among them).
        return messageOf(caught, t);
    }
  }
  return way === 'passkey' ? webauthnProblem(caught, t) : t('errors.no_answer');
}

/** A first name for the passkey: the browser and platform (the account can rename it later). */
function defaultPasskeyName(t: Translate): string {
  const platform = navigator.platform || t('signin.this_device');
  const browser = /Edg\//.test(navigator.userAgent) ? 'Edge' : /Chrome\//.test(navigator.userAgent) ? 'Chrome' : /Firefox\//.test(navigator.userAgent) ? 'Firefox' : /Safari\//.test(navigator.userAgent) ? 'Safari' : t('signin.generic_browser');
  return t('signin.default_passkey_name', { browser, platform });
}

export function RegisterPage({ transport }: { transport: Transport }) {
  const t = useT();
  // The link the page was opened with, read once: its account and invitation are the form's first values, and a whole one
  // is asked of the Hub at once, so the right form shows with no step. Not under a refused address: nothing is sent there.
  const [opened] = useState(() => registerLink(window.location.hash));
  const whole = opened.whole && transport.kind !== 'refused';
  const [account, setAccount] = useState(opened.account);
  const [invitation, setInvitation] = useState(opened.invitation);
  /** What the Hub says the link is for; null until it answered. */
  const [method, setMethod] = useState<InvitationMethod | null>(null);
  const [asking, setAsking] = useState(whole);
  // The Hub did not answer the last ask, which is the one refusal asking again can cure.
  const [silent, setSilent] = useState(false);
  // The name is the field's first value, in the language of the moment the page opened.
  const [name, setName] = useState(defaultPasskeyName(t));
  const [password, setPassword] = useState('');
  const [repeat, setRepeat] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // What the link was used for; the done state says which.
  const [done, setDone] = useState<InvitationMethod | null>(null);
  const support = passkeySupport(window.location, typeof window.PublicKeyCredential !== 'undefined', window.isSecureContext, t);

  /** Asks the Hub what the link is for; the form that follows is its answer's. */
  async function ask() {
    setAsking(true);
    setError(null);
    setSilent(false);
    try {
      const link = await api.invitationMethod(account, invitation);
      setMethod(link.method);
    } catch (caught) {
      setSilent(!(caught instanceof ApiError));
      setError(refusal(caught, 'hub', t));
    }
    setAsking(false);
  }

  useEffect(() => {
    if (whole) void ask();
  }, []);

  if (transport.kind === 'refused') {
    return (
      <main className="shell auth">
        <div className="authinner">
          <Brand />
          <section className="panel">
            {/* The language and theme, so a reader who reads no English can switch before going on (src/Preferences.tsx). */}
            <Preferences />
            <header className="panelhead">
              <h1>{t('signin.register_passkey')}</h1>
            </header>
            <div className="panelbody">
              <p className="error tint" role="alert">{t(transport.reason, { protocol: transport.protocol })}</p>
              <p className="muted">{t('signin.ask_https')}</p>
            </div>
          </section>
        </div>
      </main>
    );
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const options = await api.registerOptions(account, invitation);
      const credential = await navigator.credentials.create({ publicKey: creationOptions(options) });
      if (!(credential instanceof PublicKeyCredential)) throw new Error(t('signin.no_passkey_returned'));
      await api.register(account, invitation, name, credentialJson(credential));
      // The token is used up: drop it from the address bar and the history.
      window.history.replaceState(null, '', '/register');
      setDone('passkey');
    } catch (caught) {
      setError(refusal(caught, 'passkey', t));
      setBusy(false);
    }
  }

  /** The form of a password link: the password and the link's token go to the Hub together, once. */
  async function submitPassword(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await api.invitationPassword(account, invitation, password);
      setPassword('');
      setRepeat('');
      // The token is used up: drop it from the address bar and the history.
      window.history.replaceState(null, '', '/register');
      setDone('password');
    } catch (caught) {
      setError(refusal(caught, 'hub', t));
      setBusy(false);
    }
  }

  /** The form that takes an account and an invitation by hand: its one action asks the Hub what the link is for. */
  function check(event: FormEvent) {
    event.preventDefault();
    void ask();
  }

  const passwordProblem =
    password.length === 0 ? null : [...password].length < MIN_PASSWORD_CHARS ? t('security.password_min', { count: MIN_PASSWORD_CHARS }) : repeat.length > 0 && repeat !== password ? t('security.passwords_differ') : null;
  const passwordReady = password.length > 0 && passwordProblem === null && repeat === password;

  // The title names what the page shows; until the Hub answered, and for a link typed by hand, it is the invitation's.
  const shown = done ?? method;
  const title = t(shown === 'password' ? 'signin.register_password' : shown === 'passkey' ? 'signin.register_passkey' : 'signin.accept_invitation');

  return (
    <main className="shell auth">
      <div className="authinner">
        <Brand />
        <section className="panel">
          <Preferences />
          <header className="panelhead">
            <h1>{title}</h1>
            <LoopbackBadge transport={transport} />
          </header>
          {done === 'password' ? (
            <section className="empty">
              <h2>{t('signin.password_created')}</h2>
              <p className="muted">{t('signin.password_used_up')}</p>
              <footer>
                <HubLink className="button" href="/login">{t('signin.sign_in')}</HubLink>
              </footer>
            </section>
          ) : done === 'passkey' ? (
            <section className="empty">
              <h2>{t('signin.passkey_created')}</h2>
              <p className="muted">{t('signin.invitation_used_up')}</p>
              <footer>
                {/* The one action of the done state, as the primary control (a link in the button's geometry). */}
                <HubLink className="button" href="/login">{t('signin.sign_in')}</HubLink>
              </footer>
            </section>
          ) : asking ? (
            <div className="panelbody">
              <p className="muted" role="status">{t('signin.checking_invitation')}</p>
            </div>
          ) : method === 'password' ? (
            <form className="panelbody" onSubmit={submitPassword}>
              <p className="muted">{t('signin.set_password_intro', { account, count: MIN_PASSWORD_CHARS })}</p>
              {/* The account name is for the browser's password manager, which files the new password under it. */}
              <input type="text" name="username" value={account} autoComplete="username" readOnly hidden />
              <label>
                {t('security.new_password')}
                <input name="new-password" type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="new-password" autoFocus required disabled={busy} />
              </label>
              <label>
                {t('security.repeat_password')}
                <input name="repeat-password" type="password" value={repeat} onChange={(e) => setRepeat(e.target.value)} autoComplete="new-password" required disabled={busy} />
              </label>
              {passwordProblem && <p className="error" role="alert">{passwordProblem}</p>}
              <footer>
                <button type="submit" disabled={busy || !passwordReady}>{busy ? t('security.saving') : t('signin.set_password')}</button>
              </footer>
              {error && <p className="error tint" role="alert">{error}</p>}
            </form>
          ) : method === 'passkey' ? (
            support.ok ? (
              <form className="panelbody" onSubmit={submit} autoComplete="off">
                <p className="muted">{t('signin.invitation_intro')}</p>
                <label>
                  {t('signin.account')}
                  <input name="account" value={account} onChange={(e) => setAccount(e.target.value)} required autoFocus />
                </label>
                <label>
                  {t('signin.invitation')}
                  <input name="invitation" value={invitation} onChange={(e) => setInvitation(e.target.value)} required />
                </label>
                <label>
                  {t('signin.passkey_name')}
                  <input name="passkey-name" value={name} onChange={(e) => setName(e.target.value)} required maxLength={64} />
                </label>
                <footer>
                  <button type="submit" disabled={busy || account.length === 0 || invitation.length === 0 || name.length === 0}>{busy ? t('signin.waiting_authenticator') : t('signin.create_passkey')}</button>
                </footer>
                {error && <p className="error tint" role="alert">{error}</p>}
              </form>
            ) : (
              <div className="panelbody">
                <p className="error tint" role="alert">{support.reason}</p>
              </div>
            )
          ) : whole ? (
            // Opened with a whole link the Hub would not name: the refusal is the page (a used or expired link needs a new
            // one). Only when the Hub did not answer is asking again offered.
            <div className="panelbody">
              {error && <p className="error tint" role="alert">{error}</p>}
              {silent && (
                <footer>
                  <button type="button" className="secondary" onClick={() => void ask()}>{t('signin.try_again')}</button>
                </footer>
              )}
            </div>
          ) : (
            <form className="panelbody" onSubmit={check} autoComplete="off">
              <p className="muted">{t('signin.invitation_form_intro')}</p>
              <label>
                {t('signin.account')}
                <input name="account" value={account} onChange={(e) => setAccount(e.target.value)} required autoFocus />
              </label>
              <label>
                {t('signin.invitation')}
                <input name="invitation" value={invitation} onChange={(e) => setInvitation(e.target.value)} required />
              </label>
              <footer>
                <button type="submit" disabled={account.length === 0 || invitation.length === 0}>{t('signin.continue')}</button>
              </footer>
              {error && <p className="error tint" role="alert">{error}</p>}
            </form>
          )}
          {!done && <p className="panelnote">{t('signin.already_registered')} <HubLink href="/login">{t('signin.sign_in')}</HubLink></p>}
        </section>
      </div>
    </main>
  );
}
