import { useState } from 'react';
import { api, ApiError } from '../api';
import { credentialJson, passkeySupport, requestOptions, webauthnProblem } from '../webauthn';
import type { Transport } from '../transport';
import { Brand, LoopbackBadge } from '../Shell';

// The sign-in page: the primary action is "Sign in with a passkey"; below it sits the account and
// password form, behind the Hub's per-IP limiter and account lockout. The Hub's challenge becomes
// navigator.credentials.get and the assertion goes back to the Hub, which sets the session cookie.
// Over plain http from a non-local address the page renders that refusal; on an origin a browser
// refuses for passkeys (an IP literal, or a non-secure context) it names the reason instead of
// offering the button.
// The page is the shell's dialog card (DSH ui-primitives Modal.module.css .dialog) centred on the
// base surface, with the wordmark above it.

/** The Hub's refusal in words (its message already says what to do for the origin cases). */
function refuse(caught: unknown): string {
  if (!(caught instanceof ApiError)) return webauthnProblem(caught);
  switch (caught.code) {
    case 'passkey_refused':
      return 'The Hub refused this passkey. It may belong to another account or another Hub origin; sign in with the passkey you registered here.';
    case 'challenge_unknown':
      return 'The sign-in request expired (challenges live five minutes). Try again.';
    default:
      return caught.message;
  }
}

export function LoginPage({ transport, onSignedIn }: { transport: Transport; onSignedIn: () => void }) {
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
  const support = passkeySupport(window.location, typeof window.PublicKeyCredential !== 'undefined', window.isSecureContext);

  if (transport.kind === 'refused') {
    return (
      <main className="shell auth">
        <div className="authinner">
          <Brand />
          <section className="panel">
            <header className="panelhead">
              <h1>Sign in</h1>
            </header>
            <div className="panelbody">
              <p className="error tint" role="alert">{transport.reason}</p>
              <p className="muted">Ask the Hub's administrator for its https address.</p>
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
      if (!(credential instanceof PublicKeyCredential)) throw new Error('The browser returned no passkey.');
      await api.webauthnVerify(credentialJson(credential), keep);
      onSignedIn();
    } catch (caught) {
      setError(refuse(caught));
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
        setPasswordError(caught instanceof ApiError ? caught.message : 'The Hub did not answer.');
      }
      setPasswordBusy(false);
    }
  }

  return (
    <main className="shell auth">
      <div className="authinner">
        <Brand />
        <section className="panel">
          <header className="panelhead">
            <h1>Sign in</h1>
            <LoopbackBadge transport={transport} />
          </header>
          {support.ok ? (
            <form className="panelbody" onSubmit={(event) => { event.preventDefault(); void signIn(); }}>
              <p>Use the passkey you registered for this Hub.</p>
              <label className="check">
                <input type="checkbox" checked={keep} onChange={(e) => setKeep(e.target.checked)} />
                <span className="box" aria-hidden="true" />
                Keep me signed in (30 days)
              </label>
              <footer>
                <button type="submit" disabled={busy} autoFocus>{busy ? 'Waiting for the authenticator…' : 'Sign in with a passkey'}</button>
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
            <p>Or with the account name and password the Hub&rsquo;s administrator set:</p>
            <label>
              Account
              <input name="account" value={account} onChange={(e) => setAccount(e.target.value)} required autoComplete="username" />
            </label>
            <label>
              Password
              <input name="password" type="password" value={password} onChange={(e) => setPassword(e.target.value)} required autoComplete="current-password" />
            </label>
            {wantsCode && (
              <label>
                Authenticator code
                <input name="totp" inputMode="numeric" pattern="[0-9]*" maxLength={6} value={code} onChange={(e) => setCode(e.target.value)} required autoComplete="one-time-code" autoFocus placeholder="6 digits" />
              </label>
            )}
            {codeHint && <p className="muted" role="status">Enter the 6-digit code your authenticator app shows for this account.</p>}
            <footer>
              {/* The passkey is the primary action of the page; the password is the other way in (outlined) while a
                  passkey can be used, and the primary one where it cannot. */}
              <button type="submit" className={support.ok ? 'secondary' : undefined} disabled={passwordBusy || account.length === 0 || password.length === 0}>{passwordBusy ? 'Signing in…' : wantsCode ? 'Sign in with the code' : 'Sign in with password'}</button>
            </footer>
          </form>
          {passwordError && <p className="error tint" role="alert">{passwordError}</p>}
          {support.ok ? (
            <p className="panelnote">New here? Register your passkey with the invitation link the Hub's administrator gave you: <a href="/register">Register a passkey</a>.</p>
          ) : (
            <p className="panelnote">New here? Sign in with the account name and password the Hub's administrator gave you, then set up an authenticator app.</p>
          )}
        </section>
      </div>
    </main>
  );
}
