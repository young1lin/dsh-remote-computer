import { useState, type FormEvent } from 'react';
import { api, ApiError, messageOf } from '../api';
import { credentialJson, creationOptions, passkeySupport, webauthnProblem } from '../webauthn';
import { useT, type Translate } from '../i18n';
import type { Transport } from '../transport';
import { Brand, LoopbackBadge } from '../Shell';
import { Preferences } from '../Preferences';

// The registration page: an invitation (the administrator's Users page, the account's own
// Sign-in security page, or `account add` on the Hub's command line) is a one-time link
// /register#invitation=<token>&account=<name>; the fragment stays in the browser (it never
// travels with a request). Account and invitation can also be typed. The Hub's creation options
// become navigator.credentials.create; the new credential goes back under a name the Sign-in
// security page shows. The invitation is single-use and lives 15 minutes. The page is the shell's dialog
// card (DSH ui-primitives Modal.module.css .dialog) centred on the base surface, the wordmark above.
// Every text is a key of the `signin` texts (src/locales).

function refusal(caught: unknown, t: Translate): string {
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
  return webauthnProblem(caught, t);
}

/** A first name for the passkey: the browser and platform (the account can rename it later). */
function defaultPasskeyName(t: Translate): string {
  const platform = navigator.platform || t('signin.this_device');
  const browser = /Edg\//.test(navigator.userAgent) ? 'Edge' : /Chrome\//.test(navigator.userAgent) ? 'Chrome' : /Firefox\//.test(navigator.userAgent) ? 'Firefox' : /Safari\//.test(navigator.userAgent) ? 'Safari' : t('signin.generic_browser');
  return t('signin.default_passkey_name', { browser, platform });
}

export function RegisterPage({ transport }: { transport: Transport }) {
  const t = useT();
  const fragment = new URLSearchParams(window.location.hash.replace(/^#/, ''));
  const [account, setAccount] = useState(fragment.get('account') ?? '');
  const [invitation, setInvitation] = useState(fragment.get('invitation') ?? '');
  // The name is the field's first value, in the language of the moment the page opened.
  const [name, setName] = useState(defaultPasskeyName(t));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);
  const support = passkeySupport(window.location, typeof window.PublicKeyCredential !== 'undefined', window.isSecureContext, t);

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
      setDone(true);
    } catch (caught) {
      setError(refusal(caught, t));
      setBusy(false);
    }
  }

  return (
    <main className="shell auth">
      <div className="authinner">
        <Brand />
        <section className="panel">
          <Preferences />
          <header className="panelhead">
            <h1>{t('signin.register_passkey')}</h1>
            <LoopbackBadge transport={transport} />
          </header>
          {done ? (
            <section className="empty">
              <h2>{t('signin.passkey_created')}</h2>
              <p className="muted">{t('signin.invitation_used_up')}</p>
              <footer>
                {/* The one action of the done state, as the primary control (a link in the button's geometry). */}
                <a className="button" href="/login">{t('signin.sign_in')}</a>
              </footer>
            </section>
          ) : support.ok ? (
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
          )}
          {!done && <p className="panelnote">{t('signin.already_registered')} <a href="/login">{t('signin.sign_in')}</a></p>}
        </section>
      </div>
    </main>
  );
}
