import { useEffect, useState, type FormEvent } from 'react';
import QRCode from 'qrcode';
import { api, ApiError, messageOf, type Invitation, type PasskeySummary } from '../api';
import type { Session } from '../session';
import type { Transport } from '../transport';
import { LoopbackBadge, Shell } from '../Shell';
import { RecentActivity } from './Activity';
import { ProveDialog } from './ProveDialog';

function when(ms: number | null): string {
  return ms === null ? 'never' : new Date(ms).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
}

/** The Hub's minimum, checked here too so a short password does not cost a proof. */
const MIN_PASSWORD_CHARS = 12;

type Asking = 'totp-setup' | 'totp-off' | 'invite' | 'password';

const SUBJECTS: Record<Asking, string> = {
  'totp-setup': 'Adding an authenticator app',
  'totp-off': 'Turning two-step sign-in off',
  invite: 'Creating an invitation link',
  password: 'Changing your password',
};

/**
 * The Sign-in security page (2026-12-05: the Devices and Two-step sign-in pages merged into one): the account's
 * second factors, its password, and its recent activity (2026-12-06: the account's own audit records).
 *
 * - The authenticator app (RFC 6238): every password sign-in then needs its 6-digit code. The set-up takes two
 *   steps so a typo in the app cannot lock the account out: the Hub keeps the secret pending until one code proves
 *   the app reads it.
 * - Passkeys: the list, and an invitation link that registers one more on another device. A passkey needs the Hub
 *   on a domain name: on an IP origin the Hub has no passkeys (whoami.passkeysAvailable is false) and the page says
 *   what turns them on instead of offering them.
 * - The password: the account sets or changes its own; the account's other sessions end, this one stays.
 *
 * Adding a factor beside an existing one, turning one off, an invitation and a password change each need a
 * single-use proof of the factor the account already has (R1 of the 2026-12-04 flow review; the owner's Q1: a
 * remembered proof does not cover them), asked through ProveDialog every time; a 403 proof_required asks the same
 * way. An account with no factor sets up its first one without a proof; until then the passkey list, the invitation
 * and the password are locked by the Hub, and the page shows only the way to the first factor.
 */
export function SecurityPage({ transport, session, onSignedOut, onChanged }: { transport: Transport; session: Extract<Session, { state: 'signed-in' }>; onSignedOut: () => void; onChanged: () => void }) {
  const whoami = session.whoami;
  const factorOn = whoami.secondFactorOn;
  const [totp, setTotp] = useState<{ enabled: boolean; pending: boolean } | null>(null);
  const [setup, setSetup] = useState<{ secret: string; uri: string } | null>(null);
  const [qr, setQr] = useState<string | null>(null);
  const [code, setCode] = useState('');
  const [passkeys, setPasskeys] = useState<PasskeySummary[] | null>(null);
  const [invitation, setInvitation] = useState<Invitation | null>(null);
  const [password, setPassword] = useState('');
  const [repeat, setRepeat] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [asking, setAsking] = useState<Asking | null>(null);

  async function loadTotp() {
    try {
      setTotp(await api.totp());
    } catch (caught) {
      setError(messageOf(caught));
    }
  }

  useEffect(() => {
    void loadTotp();
  }, []);

  // The passkey list is locked by the Hub until a second factor is on; on an IP origin there is none to list.
  useEffect(() => {
    if (!factorOn || !whoami.passkeysAvailable) return;
    api
      .passkeys()
      .then((found) => setPasskeys(found.passkeys))
      .catch((caught) => setError(messageOf(caught)));
  }, [factorOn, whoami.passkeysAvailable]);

  function begin() {
    setBusy(true);
    setError(null);
    setNotice(null);
  }

  /** A refusal that asks for a proof opens the dialog for the same action; any other is shown. */
  function refused(caught: unknown, action: Asking) {
    if (caught instanceof ApiError && caught.code === 'proof_required') setAsking(action);
    else setError(messageOf(caught));
  }

  async function startTotp() {
    begin();
    try {
      const made = await api.totpSetup();
      setSetup(made);
      setQr(await QRCode.toDataURL(made.uri, { margin: 1, width: 220 }));
    } catch (caught) {
      refused(caught, 'totp-setup');
    }
    setBusy(false);
  }

  async function confirmTotp(event: FormEvent) {
    event.preventDefault();
    begin();
    try {
      await api.totpVerify(code.replace(/\s+/g, ''));
      setCode('');
      setSetup(null);
      setQr(null);
      setNotice('Two-step sign-in is on: the next password sign-in asks for a code.');
      onChanged();
      await loadTotp();
    } catch (caught) {
      setError(messageOf(caught));
    }
    setBusy(false);
  }

  async function turnTotpOff() {
    begin();
    try {
      await api.totpDisable();
      setNotice('Two-step sign-in is off: the password alone signs in again.');
      onChanged();
      await loadTotp();
    } catch (caught) {
      refused(caught, 'totp-off');
    }
    setBusy(false);
  }

  async function invite() {
    begin();
    setInvitation(null);
    try {
      setInvitation(await api.invitation(whoami.account));
    } catch (caught) {
      refused(caught, 'invite');
    }
    setBusy(false);
  }

  async function changePassword() {
    begin();
    try {
      const answer = await api.changePassword(password);
      setPassword('');
      setRepeat('');
      const others = answer.otherSessionsEnded;
      setNotice('Your password is changed.' + (others > 0 ? ` ${others} other sign-in${others === 1 ? '' : 's'} ended; this one stays.` : ''));
    } catch (caught) {
      refused(caught, 'password');
    }
    setBusy(false);
  }

  const passwordProblem =
    password.length === 0 ? null : [...password].length < MIN_PASSWORD_CHARS ? `At least ${MIN_PASSWORD_CHARS} characters.` : repeat.length > 0 && repeat !== password ? 'The two passwords differ.' : null;
  const passwordReady = password.length > 0 && passwordProblem === null && repeat === password;

  // Every action but the account's first factor asks for a single-use proof first.
  function ask(action: Asking) {
    setError(null);
    setNotice(null);
    if (action === 'totp-setup' && !factorOn) {
      void startTotp();
      return;
    }
    setAsking(action);
  }

  function proved() {
    const action = asking;
    setAsking(null);
    onChanged();
    if (action === 'totp-setup') void startTotp();
    else if (action === 'totp-off') void turnTotpOff();
    else if (action === 'invite') void invite();
    else if (action === 'password') void changePassword();
  }

  return (
    <Shell
      page="security"
      session={whoami}
      transport={transport}
      onSignedOut={onSignedOut}
      title="Sign-in security"
      intro={<>How {whoami.account} signs in: the second factor and the password. <LoopbackBadge transport={transport} /></>}
      locked={!factorOn}
    >
      {notice && <p className="notice" role="status">{notice}</p>}
      {error && <p className="error tint" role="alert">{error}</p>}

      <section className="group" aria-labelledby="security-totp">
        <h2 id="security-totp" className="grouptitle">Authenticator app</h2>
        {totp === null && !error && <p className="muted">Loading…</p>}
        {/* The status is one row (DSH AccountSection .card: the card is the row): the state and its sentence at the
            start, the one action at the far end. */}
        {totp?.enabled && (
          <div className="card rowline">
            <p className="rowtext"><span className="badge ok">on</span>Every password sign-in asks for a code from the authenticator app.</p>
            <button type="button" className="danger" disabled={busy} onClick={() => ask('totp-off')}>Turn two-step sign-in off</button>
          </div>
        )}
        {totp && !totp.enabled && !setup && (
          <div className="card rowline">
            {/* A passkey is the other second factor (owner rule of 20:35): with one, the account is not locked. */}
            <p className="rowtext">
              <span className="badge">off</span>
              {whoami.passkeys > 0 ? 'The password alone signs in; this account’s passkey is its second factor.' : 'The Hub opens no machine until this account has a second factor. An authenticator app (Google Authenticator, Microsoft Authenticator, 1Password and the like) adds a 6-digit code to every password sign-in.'}
            </p>
            <button type="button" disabled={busy} onClick={() => ask('totp-setup')}>Set up an authenticator app</button>
          </div>
        )}
        {setup && (
          <div className="card">
            <div className="cardbody">
              <div className="setup">
                {qr && (
                  <span className="qr">
                    <img src={qr} alt="QR code of the authenticator key" width={220} height={220} />
                  </span>
                )}
                <div className="setupsteps">
                  <ol className="steps">
                    <li>In the app, add an account by scanning this code (or enter the key by hand with “time based”).</li>
                  </ol>
                  <p>Key: <code>{setup.secret}</code></p>
                  {/* The proof beside the key: a field as wide as a 6-digit code, the one action at its end. */}
                  <form className="codeform" onSubmit={(event) => void confirmTotp(event)}>
                    <label>
                      The 6-digit code the app shows
                      <input name="totp" inputMode="numeric" pattern="[0-9]*" maxLength={6} value={code} onChange={(e) => setCode(e.target.value)} required autoComplete="one-time-code" autoFocus placeholder="6 digits" />
                    </label>
                    <button type="submit" disabled={busy || code.replace(/\s+/g, '').length !== 6}>{busy ? 'Checking…' : 'Confirm the code'}</button>
                  </form>
                </div>
              </div>
            </div>
          </div>
        )}
      </section>

      <section className="group" aria-labelledby="security-passkeys">
        <h2 id="security-passkeys" className="grouptitle">Passkeys</h2>
        {!whoami.passkeysAvailable ? (
          <div className="card">
            <div className="cardbody">
              <p>Passkeys are off on this Hub: it is reached at an IP address ({window.location.host}), and browsers create a passkey for a domain name only.</p>
              <p className="muted">Serve the Hub at a domain name over https (a subdomain such as hub.example.com is enough) and set it as the Hub&rsquo;s public origin: passkeys then turn on here. Until then the authenticator app above is the second factor.</p>
            </div>
          </div>
        ) : !factorOn ? (
          <div className="card">
            <div className="cardbody">
              <p className="muted">Have an invitation link from your administrator? Open it on this device to register a passkey; it is a second factor too.</p>
            </div>
          </div>
        ) : passkeys === null ? (
          <p className="muted">Loading…</p>
        ) : (
          <>
            {passkeys.length === 0 ? (
              <div className="card">
                <div className="cardbody">
                  <p className="muted">No passkey can sign in here yet.</p>
                </div>
              </div>
            ) : (
              <ul className="card list">
                {passkeys.map((passkey) => (
                  <li key={passkey.id}>
                    <span className="rowtitle">{passkey.name}</span>
                    <span className="rowmeta">{passkey.algorithm} · added {when(passkey.createdAtMs)} · last used {when(passkey.lastUsedAtMs)}</span>
                  </li>
                ))}
              </ul>
            )}
            <div className="card rowline">
              <p className="rowtext">An invitation link registers a passkey on another device: one use, within 15 minutes.</p>
              <button type="button" className="secondary" disabled={busy} onClick={() => ask('invite')}>Create invitation link</button>
            </div>
            {invitation && (
              <div className="card">
                <div className="cardbody">
                  <p>Shown here only once: pass it by hand. It expires {when(invitation.expiresAt)}.</p>
                  <p><code>{invitation.url}</code></p>
                </div>
              </div>
            )}
          </>
        )}
      </section>

      {factorOn && (
        <section className="group" aria-labelledby="security-password">
          <h2 id="security-password" className="grouptitle">Password</h2>
          <div className="card">
            <form
              className="cardbody"
              onSubmit={(event) => {
                event.preventDefault();
                if (passwordReady && !busy) ask('password');
              }}
            >
              <p className="muted">At least {MIN_PASSWORD_CHARS} characters. Your other sign-ins end when it changes; this one stays.</p>
              {/* The account name is for the browser's password manager, which files the new password under it. */}
              <input type="text" name="username" value={whoami.account} autoComplete="username" readOnly hidden />
              <label>
                New password
                <input name="new-password" type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="new-password" disabled={busy} />
              </label>
              <label>
                The same password again
                <input name="repeat-password" type="password" value={repeat} onChange={(e) => setRepeat(e.target.value)} autoComplete="new-password" disabled={busy} />
              </label>
              {passwordProblem && <p className="error" role="alert">{passwordProblem}</p>}
              <footer>
                <button type="submit" disabled={busy || !passwordReady}>{busy && asking === null ? 'Saving…' : 'Change password'}</button>
              </footer>
            </form>
          </div>
        </section>
      )}

      {/* The Hub refuses the account's records until a second factor is on, as it does its other data. */}
      {factorOn && <RecentActivity />}

      {asking && <ProveDialog subject={SUBJECTS[asking]} whoami={whoami} singleUse onProved={proved} onClose={() => setAsking(null)} />}
    </Shell>
  );
}
