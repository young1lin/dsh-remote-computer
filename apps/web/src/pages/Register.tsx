import { useState, type FormEvent } from 'react';
import { api, ApiError } from '../api';
import { credentialJson, creationOptions, passkeySupport, webauthnProblem } from '../webauthn';
import type { Transport } from '../transport';
import { Brand, LoopbackBadge } from '../Shell';

// The registration page: an invitation (the administrator's Users page, the account's own
// Sign-in security page, or `account add` on the Hub's command line) is a one-time link
// /register#invitation=<token>&account=<name>; the fragment stays in the browser (it never
// travels with a request). Account and invitation can also be typed. The Hub's creation options
// become navigator.credentials.create; the new credential goes back under a name the Sign-in
// security page shows. The invitation is single-use and lives 15 minutes. The page is the shell's dialog
// card (DSH ui-primitives Modal.module.css .dialog) centred on the base surface, the wordmark above.

function refusal(caught: unknown): string {
  if (caught instanceof ApiError) {
    switch (caught.code) {
      case 'invitation_invalid':
        return 'This invitation is not valid for that account: unknown, already used, or older than 15 minutes. Ask the Hub\'s administrator for a new one.';
      case 'passkey_exists':
        return 'A passkey with this name already exists on the account. Choose another name.';
      case 'passkeys_unavailable':
        return caught.message;
      default:
        return caught.message;
    }
  }
  return webauthnProblem(caught);
}

/** A first name for the passkey: the browser and platform (the account can rename it later). */
function defaultPasskeyName(): string {
  const platform = navigator.platform || 'this device';
  const browser = /Edg\//.test(navigator.userAgent) ? 'Edge' : /Chrome\//.test(navigator.userAgent) ? 'Chrome' : /Firefox\//.test(navigator.userAgent) ? 'Firefox' : /Safari\//.test(navigator.userAgent) ? 'Safari' : 'browser';
  return `${browser} on ${platform}`;
}

export function RegisterPage({ transport }: { transport: Transport }) {
  const fragment = new URLSearchParams(window.location.hash.replace(/^#/, ''));
  const [account, setAccount] = useState(fragment.get('account') ?? '');
  const [invitation, setInvitation] = useState(fragment.get('invitation') ?? '');
  const [name, setName] = useState(defaultPasskeyName());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);
  const support = passkeySupport(window.location, typeof window.PublicKeyCredential !== 'undefined', window.isSecureContext);

  if (transport.kind === 'refused') {
    return (
      <main className="shell auth">
        <div className="authinner">
          <Brand />
          <section className="panel">
            <header className="panelhead">
              <h1>Register a passkey</h1>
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

  async function submit(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const options = await api.registerOptions(account, invitation);
      const credential = await navigator.credentials.create({ publicKey: creationOptions(options) });
      if (!(credential instanceof PublicKeyCredential)) throw new Error('The browser returned no passkey.');
      await api.register(account, invitation, name, credentialJson(credential));
      // The token is used up: drop it from the address bar and the history.
      window.history.replaceState(null, '', '/register');
      setDone(true);
    } catch (caught) {
      setError(refusal(caught));
      setBusy(false);
    }
  }

  return (
    <main className="shell auth">
      <div className="authinner">
        <Brand />
        <section className="panel">
          <header className="panelhead">
            <h1>Register a passkey</h1>
            <LoopbackBadge transport={transport} />
          </header>
          {done ? (
            <section className="empty">
              <h2>Passkey created</h2>
              <p className="muted">The invitation is used up. Sign in on this device with the passkey you just made.</p>
              <footer>
                {/* The one action of the done state, as the primary control (a link in the button's geometry). */}
                <a className="button" href="/login">Sign in</a>
              </footer>
            </section>
          ) : support.ok ? (
            <form className="panelbody" onSubmit={submit} autoComplete="off">
              <p className="muted">The invitation came from the Hub&apos;s administrator (a link valid once for 15 minutes). Give this passkey a name you will recognise on the Sign-in security page.</p>
              <label>
                Account
                <input name="account" value={account} onChange={(e) => setAccount(e.target.value)} required autoFocus />
              </label>
              <label>
                Invitation
                <input name="invitation" value={invitation} onChange={(e) => setInvitation(e.target.value)} required />
              </label>
              <label>
                Passkey name
                <input name="passkey-name" value={name} onChange={(e) => setName(e.target.value)} required maxLength={64} />
              </label>
              <footer>
                <button type="submit" disabled={busy || account.length === 0 || invitation.length === 0 || name.length === 0}>{busy ? 'Waiting for the authenticator…' : 'Create passkey'}</button>
              </footer>
              {error && <p className="error tint" role="alert">{error}</p>}
            </form>
          ) : (
            <div className="panelbody">
              <p className="error tint" role="alert">{support.reason}</p>
            </div>
          )}
          {!done && <p className="panelnote">Already registered? <a href="/login">Sign in</a></p>}
        </section>
      </div>
    </main>
  );
}
