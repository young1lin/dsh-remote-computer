import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from 'react';
import { api, ApiError, messageOf, type MachineDays, type Whoami } from '../api';
import { useT, type Translate } from '../i18n';
import { proofGuard } from '../proof-guard';
import { credentialJson, requestOptions, webauthnProblem } from '../webauthn';
import { LifetimeField } from './LifetimeField';

// The fresh proof of a second factor before an Open, a renewal or a revoke (owner rules of 2026-12-03 20:05,
// 20:37, 20:45 and 21:10): a
// dialog on the geometry of DSH's Modal (ui-primitives Modal.module.css .root/.mask/.dialog/.header/.title/
// .description/.body/.footer) asking for the authenticator app's code (two-step sign-in on) and for a passkey
// (the account has one), either way once, or with this device trusted for seven days when asked (owner decision
// of 2026-12-16, which replaced the ten minutes of 2026-12-03 20:45). The proof is sent as { code | assertion,
// remember? }; the caller refreshes whoami and goes on with what the proof was for. The box is checked by default
// (a technical default the owner may turn over), so the usual Open asks once a week; unticked, every Open and
// every revoke asks. A singleUse dialog (changing a factor or inviting one: the owner's Q1 of 2026-12-04) has no
// box, because the Hub takes a single-use proof only for those. The Hub ends a trust with its session, and the
// Sessions card of the Sign-in security page shows every session and ends any other one.

/** The Hub's refusal in words for a proof (commit f0a5163); other codes as `messageOf` puts them: the app's
 *  text for a code the dictionaries name, the Hub's message for any other. */
function refusal(caught: unknown, way: 'code' | 'passkey', t: Translate): string {
  if (caught instanceof ApiError) {
    switch (caught.code) {
      case 'totp_wrong':
        return t('add.code_wrong');
      case 'totp_off':
        return t('add.totp_off');
      case 'no_passkey':
        return t('add.no_passkey');
      default:
        if (way === 'passkey' && caught.status !== 423) return t('add.passkey_failed');
        return messageOf(caught, t);
    }
  }
  return way === 'passkey' ? webauthnProblem(caught, t) : t('errors.no_answer');
}

export function ProveDialog({ subject, whoami, lifetime, singleUse, onProved, onClose }: { subject: string; whoami: Whoami; lifetime?: { value: MachineDays; onChange: (days: MachineDays) => void }; singleUse?: boolean; onProved: () => void; onClose: () => void }) {
  const t = useT();
  const [code, setCode] = useState('');
  // Checked by default (2026-12-16): trust this device for seven days.
  const [remember, setRemember] = useState(true);
  const [busy, setBusy] = useState<null | 'code' | 'passkey'>(null);
  const [error, setError] = useState<string | null>(null);
  const dialogRef = useRef<HTMLDivElement>(null);
  const opener = useRef<HTMLElement | null>(null);
  const close = useRef(onClose);
  close.current = onClose;
  // One proof at a time; Escape and the mask wait for its answer, and an answer after the dialog is gone acts on
  // nothing (src/proof-guard.ts).
  const [guard] = useState(proofGuard);
  const withCode = whoami.totpEnabled;

  // The dialog takes the focus and gives it back; Escape closes it unless a proof is on its way; Tab stays inside.
  useEffect(() => {
    guard.opened();
    opener.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const first = dialogRef.current?.querySelector<HTMLElement>('input, button:not(.dialogclose)');
    first?.focus();
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        if (guard.mayClose()) close.current();
      }
    };
    document.addEventListener('keydown', onKey);
    return () => {
      guard.closed();
      document.removeEventListener('keydown', onKey);
      opener.current?.focus();
    };
  }, [guard]);

  function keepFocus(event: KeyboardEvent<HTMLDivElement>) {
    if (event.key !== 'Tab') return;
    const items = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement | HTMLInputElement>('button, input, [href], select, textarea')).filter((item) => !item.disabled);
    if (items.length === 0) return;
    const first = items[0]!;
    const last = items[items.length - 1]!;
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }

  async function proveWithCode(event: FormEvent) {
    event.preventDefault();
    const digits = code.replace(/\s+/g, '');
    if (digits.length !== 6 || !guard.begin()) return;
    setBusy('code');
    setError(null);
    try {
      await api.proveWithCode(digits, remember && !singleUse);
      if (guard.settle()) onProved();
    } catch (caught) {
      guard.fail();
      setError(refusal(caught, 'code', t));
      setBusy(null);
    }
  }

  async function proveWithPasskey() {
    if (!guard.begin()) return;
    setBusy('passkey');
    setError(null);
    try {
      const options = await api.proveOptions();
      const credential = await navigator.credentials.get({ publicKey: requestOptions(options) });
      if (!(credential instanceof PublicKeyCredential)) throw new Error(t('add.no_passkey_returned'));
      await api.proveWithPasskey(credentialJson(credential), remember && !singleUse);
      if (guard.settle()) onProved();
    } catch (caught) {
      guard.fail();
      setError(refusal(caught, 'passkey', t));
      setBusy(null);
    }
  }

  const disabled = busy !== null;
  return (
    <div
      className="modal"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && guard.mayClose()) onClose();
      }}
    >
      <div className="mask" aria-hidden="true" />
      <div className="panel" role="dialog" aria-modal="true" aria-labelledby="prove-title" ref={dialogRef} onKeyDown={keepFocus}>
        <div className="panelhead">
          <h2 id="prove-title">{t('add.prove_title')}</h2>
          <button type="button" className="dialogclose" aria-label={t('add.close')} onClick={onClose} disabled={disabled}>
            <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
              <path d="M4 4l8 8M12 4l-8 8" />
            </svg>
          </button>
        </div>
        <form
          className="panelbody"
          onSubmit={(event) => {
            if (withCode) void proveWithCode(event);
            else event.preventDefault();
          }}
        >
          <p>{t('add.prove_intro', { subject })}</p>
          {lifetime && <LifetimeField value={lifetime.value} onChange={lifetime.onChange} disabled={disabled} />}
          {withCode && (
            <label>
              {t('add.code_label')}
              <input name="totp" inputMode="numeric" pattern="[0-9]*" maxLength={6} value={code} onChange={(e) => setCode(e.target.value)} autoComplete="one-time-code" autoFocus placeholder={t('add.code_placeholder')} disabled={disabled} />
            </label>
          )}
          {whoami.passkeys > 0 && (
            <button type="button" className={withCode ? 'secondary' : undefined} disabled={disabled} autoFocus={!withCode} onClick={() => void proveWithPasskey()}>
              {busy === 'passkey' ? t('add.passkey_waiting') : t('add.passkey_use')}
            </button>
          )}
          {!withCode && whoami.passkeys === 0 && <p className="muted">{t('add.no_factor')}</p>}
          {!singleUse && (
            <label className="check">
              <input type="checkbox" name="remember" checked={remember} onChange={(e) => setRemember(e.target.checked)} disabled={disabled} />
              <span className="box" aria-hidden="true" />
              {t('add.remember')}
            </label>
          )}
          {error && <p className="error tint" role="alert">{error}</p>}
          <footer>
            <button type="button" className="secondary" onClick={onClose} disabled={disabled}>{t('add.cancel')}</button>
            {withCode && <button type="submit" disabled={disabled || code.replace(/\s+/g, '').length !== 6}>{busy === 'code' ? t('add.checking') : t('add.confirm_code')}</button>}
          </footer>
        </form>
      </div>
    </div>
  );
}
