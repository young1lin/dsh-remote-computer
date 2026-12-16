import { useEffect, useState, type FormEvent } from 'react';
import QRCode from 'qrcode';
import { api, ApiError, messageOf, type Invitation, type PasskeySummary, type SessionSummary, type Sessions } from '../api';
import { intlTag, useLocale, useT, type Locale, type MessageKey } from '../i18n';
import type { Session } from '../session';
import type { Transport } from '../transport';
import { describeClient } from '../ua';
import { LoopbackBadge, Shell } from '../Shell';
import { RecentActivity } from './Activity';
import { ProveDialog } from './ProveDialog';

/** A moment in the reader's language (month, day, time). */
function when(ms: number, locale: Locale): string {
  return new Date(ms).toLocaleString(intlTag(locale), { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
}

/** The Hub's minimum, checked here too so a short password does not cost a proof. */
const MIN_PASSWORD_CHARS = 12;

type Asking = 'totp-setup' | 'totp-off' | 'invite' | 'password' | 'passkey-remove';

/** What the proof dialog says each action is: a key of the `security` texts, put into words at render time. */
const SUBJECTS: Record<Asking, MessageKey> = {
  'totp-setup': 'security.subject_totp_setup',
  'totp-off': 'security.subject_totp_off',
  invite: 'security.subject_invite',
  password: 'security.subject_password',
  'passkey-remove': 'security.subject_passkey_remove',
};

/**
 * The Sign-in security page (2026-12-05: the Devices and Two-step sign-in pages merged into one): the account's
 * second factors, its password, and its recent activity (2026-12-06: the account's own audit records).
 *
 * - The authenticator app (RFC 6238): every password sign-in then needs its 6-digit code. The set-up takes two
 *   steps so a typo in the app cannot lock the account out: the Hub keeps the secret pending until one code proves
 *   the app reads it.
 * - Passkeys: the list, an invitation link that registers one more on another device, and the removal of one
 *   (2026-12-06: a device that is gone), after the proof. The Hub keeps the last way to sign in (409 passkey_last).
 *   A passkey needs the Hub on a domain name: on an IP origin the Hub has no passkeys (whoami.passkeysAvailable
 *   is false) and the page says what turns them on instead of offering them.
 * - The password: the account sets or changes its own; the account's other sessions end, this one stays.
 * - The sessions (2026-12-16): every live sign-in of the account - the browser, the address of the sign-in, the
 *   latest address, the times, and whether its device is trusted - with the way to end another of them. It takes
 *   no proof (it ends access and hands out nothing); the current session is ended by signing out.
 *
 * Adding a factor beside an existing one, turning one off, an invitation and a password change each need a
 * single-use proof of the factor the account already has (R1 of the 2026-12-04 flow review; the owner's Q1: a
 * trusted device does not cover them), asked through ProveDialog every time; a 403 proof_required asks the same
 * way. An account with no factor sets up its first one without a proof; until then the passkey list, the invitation
 * and the password are locked by the Hub, and the page shows only the way to the first factor.
 */
export function SecurityPage({ transport, session, onSignedOut, onChanged }: { transport: Transport; session: Extract<Session, { state: 'signed-in' }>; onSignedOut: () => void; onChanged: () => void }) {
  const t = useT();
  const locale = useLocale();
  const whoami = session.whoami;
  const factorOn = whoami.secondFactorOn;
  const [totp, setTotp] = useState<{ enabled: boolean; pending: boolean } | null>(null);
  const [setup, setSetup] = useState<{ secret: string; uri: string } | null>(null);
  const [qr, setQr] = useState<string | null>(null);
  const [code, setCode] = useState('');
  const [passkeys, setPasskeys] = useState<PasskeySummary[] | null>(null);
  const [sessions, setSessions] = useState<Sessions | null>(null);
  const [removing, setRemoving] = useState<PasskeySummary | null>(null);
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
      setError(messageOf(caught, t));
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
      .catch((caught) => setError(messageOf(caught, t)));
  }, [factorOn, whoami.passkeysAvailable]);

  // The sessions are locked by the Hub until a second factor is on, as the passkeys are.
  useEffect(() => {
    if (!factorOn) return;
    api
      .sessions()
      .then(setSessions)
      .catch((caught) => setError(messageOf(caught, t)));
  }, [factorOn]);

  function begin() {
    setBusy(true);
    setError(null);
    setNotice(null);
  }

  /** A refusal that asks for a proof opens the dialog for the same action; any other is shown. */
  function refused(caught: unknown, action: Asking) {
    if (caught instanceof ApiError && caught.code === 'proof_required') setAsking(action);
    else setError(messageOf(caught, t));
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
      setNotice(t('security.notice_totp_on'));
      onChanged();
      await loadTotp();
    } catch (caught) {
      setError(messageOf(caught, t));
    }
    setBusy(false);
  }

  async function turnTotpOff() {
    begin();
    try {
      await api.totpDisable();
      setNotice(t('security.notice_totp_off'));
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
      setNotice(others > 0 ? t(others === 1 ? 'security.notice_password_changed_others_one' : 'security.notice_password_changed_others_other', { count: others }) : t('security.notice_password_changed'));
    } catch (caught) {
      refused(caught, 'password');
    }
    setBusy(false);
  }

  /** Remove one of the account's passkeys, after the proof: the list and the counts are read again. */
  async function removePasskey(passkey: PasskeySummary) {
    begin();
    try {
      await api.passkeyRemove(passkey.id);
      setNotice(t('security.notice_passkey_removed', { name: passkey.name }));
      onChanged();
      setPasskeys((await api.passkeys()).passkeys);
    } catch (caught) {
      refused(caught, 'passkey-remove');
    }
    setBusy(false);
  }

  const passwordProblem =
    password.length === 0 ? null : [...password].length < MIN_PASSWORD_CHARS ? t('security.password_min', { count: MIN_PASSWORD_CHARS }) : repeat.length > 0 && repeat !== password ? t('security.passwords_differ') : null;
  const passwordReady = password.length > 0 && passwordProblem === null && repeat === password;
  // The sessions other than this page's own: what "End all others" is about, and whether there is anything to end.
  const otherSessions = sessions === null ? 0 : sessions.sessions.filter((row) => row.id !== sessions.current).length;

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

  /** The removal of one passkey: the same proof, and the passkey the dialog and the call are about. */
  function askRemove(passkey: PasskeySummary) {
    setError(null);
    setNotice(null);
    setRemoving(passkey);
    setAsking('passkey-remove');
  }

  /** The end of another live session (2026-12-16): no proof; the browser that held it is signed out at once. */
  async function endSession(row: SessionSummary) {
    begin();
    try {
      await api.sessionEnd(row.id);
      setNotice(t('security.notice_session_ended', { device: describeClient(row.client) || t('security.sessions_unknown_device') }));
      setSessions(await api.sessions());
    } catch (caught) {
      setError(messageOf(caught, t));
    }
    setBusy(false);
  }

  /** The end of every other live session at once (2026-12-16, later the same day): one button for a lost phone; this browser's stays. */
  async function endOtherSessions() {
    begin();
    try {
      const { ended } = await api.sessionsEndOthers();
      setNotice(t('security.notice_sessions_ended', { count: String(ended) }));
      setSessions(await api.sessions());
    } catch (caught) {
      setError(messageOf(caught, t));
    }
    setBusy(false);
  }

  /** The current session's own row: ending it is signing out, the shell's way out. */
  async function signOutThis() {
    begin();
    try {
      await api.logout();
      onSignedOut();
    } catch (caught) {
      setError(messageOf(caught, t));
      setBusy(false);
    }
  }

  function proved() {
    const action = asking;
    setAsking(null);
    onChanged();
    if (action === 'totp-setup') void startTotp();
    else if (action === 'totp-off') void turnTotpOff();
    else if (action === 'invite') void invite();
    else if (action === 'password') void changePassword();
    else if (action === 'passkey-remove' && removing) void removePasskey(removing);
  }

  return (
    <Shell
      page="security"
      session={whoami}
      transport={transport}
      onSignedOut={onSignedOut}
      title={t('shell.nav_security')}
      intro={<>{t('security.intro', { account: whoami.account })} <LoopbackBadge transport={transport} /></>}
      locked={!factorOn}
    >
      {notice && <p className="notice" role="status">{notice}</p>}
      {error && <p className="error tint" role="alert">{error}</p>}

      <section className="group" aria-labelledby="security-totp">
        <h2 id="security-totp" className="grouptitle">{t('security.totp_title')}</h2>
        {totp === null && !error && <p className="muted">{t('shell.loading')}</p>}
        {/* The status is one row (DSH AccountSection .card: the card is the row): the state and its sentence at the
            start, the one action at the far end. */}
        {totp?.enabled && (
          <div className="card rowline">
            <p className="rowtext"><span className="badge ok">{t('security.state_on')}</span>{t('security.totp_on_text')}</p>
            <button type="button" className="danger" disabled={busy} onClick={() => ask('totp-off')}>{t('security.totp_turn_off')}</button>
          </div>
        )}
        {totp && !totp.enabled && !setup && (
          <div className="card rowline">
            {/* A passkey is the other second factor (owner rule of 20:35): with one, the account is not locked. */}
            <p className="rowtext">
              <span className="badge">{t('security.state_off')}</span>
              {whoami.passkeys > 0 ? t('security.totp_off_passkey_text') : t('security.totp_off_locked_text')}
            </p>
            <button type="button" disabled={busy} onClick={() => ask('totp-setup')}>{t('security.totp_set_up')}</button>
          </div>
        )}
        {setup && (
          <div className="card">
            <div className="cardbody">
              <div className="setup">
                {qr && (
                  <span className="qr">
                    <img src={qr} alt={t('security.qr_alt')} width={220} height={220} />
                  </span>
                )}
                <div className="setupsteps">
                  <ol className="steps">
                    <li>{t('security.setup_step_scan')}</li>
                  </ol>
                  <p>{t('security.key_label')} <code>{setup.secret}</code></p>
                  {/* The proof beside the key: a field as wide as a 6-digit code, the one action at its end. */}
                  <form className="codeform" onSubmit={(event) => void confirmTotp(event)}>
                    <label>
                      {t('security.code_label')}
                      <input name="totp" inputMode="numeric" pattern="[0-9]*" maxLength={6} value={code} onChange={(e) => setCode(e.target.value)} required autoComplete="one-time-code" autoFocus placeholder={t('security.six_digits')} />
                    </label>
                    <button type="submit" disabled={busy || code.replace(/\s+/g, '').length !== 6}>{busy ? t('security.checking') : t('security.confirm_code')}</button>
                  </form>
                </div>
              </div>
            </div>
          </div>
        )}
      </section>

      <section className="group" aria-labelledby="security-passkeys">
        <h2 id="security-passkeys" className="grouptitle">{t('security.passkeys_title')}</h2>
        {!whoami.passkeysAvailable ? (
          <div className="card">
            <div className="cardbody">
              <p>{t('security.passkeys_off_ip', { host: window.location.host })}</p>
              <p className="muted">{t('security.passkeys_off_hint')}</p>
            </div>
          </div>
        ) : !factorOn ? (
          <div className="card">
            <div className="cardbody">
              <p className="muted">{t('security.passkeys_locked_hint')}</p>
            </div>
          </div>
        ) : passkeys === null ? (
          <p className="muted">{t('shell.loading')}</p>
        ) : (
          <>
            {passkeys.length === 0 ? (
              <div className="card">
                <div className="cardbody">
                  <p className="muted">{t('security.no_passkeys')}</p>
                </div>
              </div>
            ) : (
              <ul className="card list">
                {passkeys.map((passkey) => (
                  <li key={passkey.id}>
                    <span className="rowtitle">{passkey.name}</span>
                    <span className="rowmeta">{t('security.passkey_meta', { algorithm: passkey.algorithm, added: when(passkey.createdAtMs, locale), used: passkey.lastUsedAtMs === null ? t('security.never') : when(passkey.lastUsedAtMs, locale) })}</span>
                    <span className="rowactions">
                      <button type="button" className="small danger" disabled={busy} aria-label={t('security.remove_passkey_named', { name: passkey.name })} title={t('security.remove_passkey_named', { name: passkey.name })} onClick={() => askRemove(passkey)}>{t('security.remove_passkey')}</button>
                    </span>
                  </li>
                ))}
              </ul>
            )}
            <div className="card rowline">
              <p className="rowtext">{t('security.invitation_row_text')}</p>
              <button type="button" className="secondary" disabled={busy} onClick={() => ask('invite')}>{t('security.create_invitation')}</button>
            </div>
            {invitation && (
              <div className="card">
                <div className="cardbody">
                  <p>{t('security.invitation_shown_once', { when: when(invitation.expiresAt, locale) })}</p>
                  <p><code>{invitation.url}</code></p>
                </div>
              </div>
            )}
          </>
        )}
      </section>

      {factorOn && (
        <section className="group" aria-labelledby="security-password">
          <h2 id="security-password" className="grouptitle">{t('security.password_title')}</h2>
          <div className="card">
            <form
              className="cardbody"
              onSubmit={(event) => {
                event.preventDefault();
                if (passwordReady && !busy) ask('password');
              }}
            >
              <p className="muted">{t('security.password_hint', { count: MIN_PASSWORD_CHARS })}</p>
              {/* The account name is for the browser's password manager, which files the new password under it. */}
              <input type="text" name="username" value={whoami.account} autoComplete="username" readOnly hidden />
              <label>
                {t('security.new_password')}
                <input name="new-password" type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="new-password" disabled={busy} />
              </label>
              <label>
                {t('security.repeat_password')}
                <input name="repeat-password" type="password" value={repeat} onChange={(e) => setRepeat(e.target.value)} autoComplete="new-password" disabled={busy} />
              </label>
              {passwordProblem && <p className="error" role="alert">{passwordProblem}</p>}
              <footer>
                <button type="submit" disabled={busy || !passwordReady}>{busy && asking === null ? t('security.saving') : t('security.change_password')}</button>
              </footer>
            </form>
          </div>
        </section>
      )}

      {factorOn && (
        <section className="group" aria-labelledby="security-sessions">
          <h2 id="security-sessions" className="grouptitle">{t('security.sessions_title')}</h2>
          <p className="muted">{t('security.sessions_text')}</p>
          {sessions === null ? (
            <p className="muted">{t('shell.loading')}</p>
          ) : sessions.sessions.length === 0 ? (
            <div className="card">
              <div className="cardbody">
                <p className="muted">{t('security.sessions_none')}</p>
              </div>
            </div>
          ) : (
            <ul className="card list">
              {sessions.sessions.map((row) => {
                const current = row.id === sessions.current;
                // The latest address is the one to judge a session by; the sign-in's is named when it differs.
                const address = row.lastIp ?? row.signInIp;
                const from = row.signInIp !== null && row.signInIp !== address ? t('security.session_signed_in_from', { origin: row.signInIp }) : '';
                return (
                  <li key={row.id}>
                    <span className="rowtitle">
                      {describeClient(row.client) || t('security.sessions_unknown_device')}{' '}
                      {current && <span className="badge ok">{t('security.sessions_this_device')}</span>}
                      {row.trustedUntilMs !== null && row.trustedUntilMs > Date.now() && <span className="badge">{t('security.sessions_trusted', { until: when(row.trustedUntilMs, locale) })}</span>}
                    </span>
                    <span className="rowmeta">
                      {t('security.session_meta', { ip: address ?? t('security.sessions_unknown_address'), from, signedIn: when(row.createdAtMs, locale), used: when(row.lastSeenAtMs, locale) })}
                    </span>
                    <span className="rowactions">
                      {/* Ending the current session is signing out, the shell's way: its row says so and does it. */}
                      {current ? (
                        <button type="button" className="small" disabled={busy} onClick={() => void signOutThis()}>
                          {t('security.sessions_end_self')}
                        </button>
                      ) : (
                        <button type="button" className="small danger" disabled={busy} onClick={() => void endSession(row)}>
                          {t('security.sessions_end')}
                        </button>
                      )}
                    </span>
                  </li>
                );
              })}
            </ul>
          )}
          {/* The state is said in words, so a page with one session does not read as a page without the card. */}
          {sessions !== null && (
            <div className="card rowline">
              <p className="rowtext">{otherSessions === 0 ? t('security.sessions_only_this') : t('security.sessions_end_all_text', { count: String(otherSessions) })}</p>
              <button type="button" className="danger" disabled={busy || otherSessions === 0} onClick={() => void endOtherSessions()}>
                {t('security.sessions_end_all')}
              </button>
            </div>
          )}
        </section>
      )}

      {/* The Hub refuses the account's records until a second factor is on, as it does its other data. */}
      {factorOn && <RecentActivity />}

      {asking && <ProveDialog subject={t(SUBJECTS[asking])} whoami={whoami} singleUse onProved={proved} onClose={() => setAsking(null)} />}
    </Shell>
  );
}
