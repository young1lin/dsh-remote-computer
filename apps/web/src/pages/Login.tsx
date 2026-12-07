import { HubLink } from '../navigation';
import { useState } from 'react';
import { api, ApiError, messageOf } from '../api';
import { credentialJson, passkeySupport, requestOptions, webauthnProblem } from '../webauthn';
import { useT, type Translate } from '../i18n';
import type { Transport } from '../transport';
import { Brand, LoopbackBadge } from '../Shell';
import { Preferences } from '../Preferences';

// The sign-in page: the primary action is "Sign in with a passkey"; below it sits the account and
// password form, behind the Hub's per-IP limiter and account lockout. The Hub's challenge becomes
// navigator.credentials.get and the assertion goes back to the Hub, which sets the session cookie.
// Over plain http from a non-local address the page renders that refusal; on an origin a browser
// refuses for passkeys (an IP literal, or a non-secure context) it names the reason instead of
// offering the button.
// The page is the shell's dialog card (DSH ui-primitives Modal.module.css .dialog) centred on the
// base surface, with the wordmark above it. Every text is a key of the `signin` texts (src/locales).

/** The Hub's refusal in words: the page's own for the two passkey cases, messageOf's for every other code. */
function refuse(caught: unknown, t: Translate): string {
  if (!(caught instanceof ApiError)) return webauthnProblem(caught, t);
  switch (caught.code) {
    case 'passkey_refused':
      return t('signin.passkey_refused');
    case 'challenge_unknown':
      return t('signin.challenge_unknown');
    default:
      return messageOf(caught, t);
  }
}

export function LoginPage({ transport, onSignedIn }: { transport: Transport; onSignedIn: () => void }) {
  const t = useT();
  const [keep, setKeep] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [account, setAccount] = useState('');
  const [password, setPassword] = useState('');
  const [code, setCode] = useState('');
  const [wantsCode, setWantsCode] = useState(false);
  const [codeHint, setCodeHint] = useState(false);
  const [passwordBusy, setPasswordBusy] = useState(false);
  const [passwordError, setPasswordError] = useState<string | null>(null);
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
              <h1>{t('signin.title')}</h1>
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

  async function signIn() {
    setBusy(true);
    setError(null);
    try {
      const options = await api.webauthnOptions();
      const credential = await navigator.credentials.get({ publicKey: requestOptions(options) });
      if (!(credential instanceof PublicKeyCredential)) throw new Error(t('signin.no_passkey_returned'));
      await api.webauthnVerify(credentialJson(credential), keep);
      onSignedIn();
    } catch (caught) {
      setError(refuse(caught, t));
      setBusy(false);
    }
  }

  // The account and password form; a second step asks for the authenticator code when the Hub
  // answers totp_required (two-step sign-in on the account).
  async function signInWithPassword() {
    setPasswordBusy(true);
    setPasswordError(null);
    setCodeHint(false);
    try {
      await api.login(account, password, keep, wantsCode ? code.replace(/\s+/g, '') : undefined);
      setPassword('');
      setCode('');
      onSignedIn();
    } catch (caught) {
      if (caught instanceof ApiError && caught.code === 'totp_required') {
        // The Hub asks for the code: the field appears with its instruction, which is a step, not a failure.
        setWantsCode(true);
        setCodeHint(true);
      } else {
        setPasswordError(messageOf(caught, t));
      }
      setPasswordBusy(false);
    }
  }

  return (
    <main className="shell auth">
      <div className="authinner">
        <Brand />
        <section className="panel">
          <Preferences />
          <header className="panelhead">
            <h1>{t('signin.title')}</h1>
            <LoopbackBadge transport={transport} />
          </header>
          {support.ok ? (
            <form className="panelbody" onSubmit={(event) => { event.preventDefault(); void signIn(); }}>
              <p>{t('signin.use_passkey')}</p>
              <label className="check">
                <input type="checkbox" checked={keep} onChange={(e) => setKeep(e.target.checked)} />
                <span className="box" aria-hidden="true" />
                {t('signin.keep_signed_in')}
              </label>
              <footer>
                <button type="submit" disabled={busy} autoFocus>{busy ? t('signin.waiting_authenticator') : t('signin.sign_in_with_passkey')}</button>
              </footer>
            </form>
          ) : (
            <div className="panelbody">
              <p className="error tint" role="alert">{support.reason}</p>
            </div>
          )}
          {error && <p className="error tint" role="alert">{error}</p>}
          <div className="divider" />
          <form className="panelbody" onSubmit={(event) => { event.preventDefault(); void signInWithPassword(); }}>
            <p>{t('signin.or_password')}</p>
            <label>
              {t('signin.account')}
              <input name="account" value={account} onChange={(e) => setAccount(e.target.value)} required autoComplete="username" />
            </label>
            <label>
              {t('signin.password')}
              <input name="password" type="password" value={password} onChange={(e) => setPassword(e.target.value)} required autoComplete="current-password" />
            </label>
            {wantsCode && (
              <label>
                {t('signin.authenticator_code')}
                <input name="totp" inputMode="numeric" pattern="[0-9]*" maxLength={6} value={code} onChange={(e) => setCode(e.target.value)} required autoComplete="one-time-code" autoFocus placeholder={t('signin.six_digits')} />
              </label>
            )}
            {codeHint && <p className="muted" role="status">{t('signin.code_hint')}</p>}
            <footer>
              {/* The passkey is the primary action of the page; the password is the other way in (outlined) while a
                  passkey can be used, and the primary one where it cannot. */}
              <button type="submit" className={support.ok ? 'secondary' : undefined} disabled={passwordBusy || account.length === 0 || password.length === 0}>{passwordBusy ? t('signin.signing_in') : wantsCode ? t('signin.sign_in_with_code') : t('signin.sign_in_with_password')}</button>
            </footer>
          </form>
          {passwordError && <p className="error tint" role="alert">{passwordError}</p>}
          {support.ok ? (
            <p className="panelnote">{t('signin.new_here_passkey')} <HubLink href="/register">{t('signin.register_passkey')}</HubLink>.</p>
          ) : (
            <p className="panelnote">{t('signin.new_here_password')}</p>
          )}
        </section>
      </div>
    </main>
  );
}
