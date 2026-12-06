import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from 'react';
import { api, ApiError, type MachineDays, type Whoami } from '../api';
import { proofGuard } from '../proof-guard';
import { credentialJson, requestOptions, webauthnProblem } from '../webauthn';
import { LifetimeField } from './LifetimeField';

// The fresh proof of a second factor before an Open, a renewal or a revoke (owner rules of 2026-12-03 20:05,
// 20:37, 20:45 and 21:10): a
// dialog on the geometry of DSH's Modal (ui-primitives Modal.module.css .root/.mask/.dialog/.header/.title/
// .description/.body/.footer) asking for the authenticator app's code (two-step sign-in on) and for a passkey
// (the account has one), either way once, or remembered for ten minutes on this device when asked. The proof is
// sent as { code | assertion, remember? }; the caller refreshes whoami and goes on with what the proof was for.
// The ten-minute window is opt-in: the box is unchecked by default, so every Open and every revoke asks. A
// singleUse dialog (changing a factor or inviting one: the owner's Q1 of 2026-12-04) has no box, because the Hub
// takes a single-use proof only for those.

/** The Hub's refusal in words for a proof (commit f0a5163); other codes keep the Hub's message. */
function refusal(caught: unknown, way: 'code' | 'passkey'): string {
  if (caught instanceof ApiError) {
    switch (caught.code) {
      case 'totp_wrong':
        return 'That code is wrong or was already used.';
      case 'totp_off':
        return 'The authenticator app is off for this account; use a passkey.';
      case 'no_passkey':
        return 'This account has no passkey; use a code.';
      default:
        if (way === 'passkey' && caught.status !== 423) return 'The passkey did not verify; try again or use a code.';
        return caught.message;
    }
  }
  return way === 'passkey' ? webauthnProblem(caught) : 'The Hub did not answer.';
}

export function ProveDialog({ subject, whoami, lifetime, singleUse, onProved, onClose }: { subject: string; whoami: Whoami; lifetime?: { value: MachineDays; onChange: (days: MachineDays) => void }; singleUse?: boolean; onProved: () => void; onClose: () => void }) {
  const [code, setCode] = useState('');
  const [remember, setRemember] = useState(false);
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
      setError(refusal(caught, 'code'));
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
      if (!(credential instanceof PublicKeyCredential)) throw new Error('The browser returned no passkey.');
      await api.proveWithPasskey(credentialJson(credential), remember && !singleUse);
      if (guard.settle()) onProved();
    } catch (caught) {
      guard.fail();
      setError(refusal(caught, 'passkey'));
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
          <h2 id="prove-title">Confirm it&rsquo;s you</h2>
          <button type="button" className="dialogclose" aria-label="Close" onClick={onClose} disabled={disabled}>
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
          <p>{subject} needs a fresh second factor.</p>
          {lifetime && <LifetimeField value={lifetime.value} onChange={lifetime.onChange} disabled={disabled} />}
          {withCode && (
            <label>
              The 6-digit code your authenticator app shows
              <input name="totp" inputMode="numeric" pattern="[0-9]*" maxLength={6} value={code} onChange={(e) => setCode(e.target.value)} autoComplete="one-time-code" autoFocus placeholder="6 digits" disabled={disabled} />
            </label>
          )}
          {whoami.passkeys > 0 && (
            <button type="button" className={withCode ? 'secondary' : undefined} disabled={disabled} autoFocus={!withCode} onClick={() => void proveWithPasskey()}>
              {busy === 'passkey' ? 'Waiting for the passkey…' : 'Use a passkey'}
            </button>
          )}
          {!withCode && whoami.passkeys === 0 && <p className="muted">This account has no second factor yet.</p>}
          {!singleUse && (
            <label className="check">
              <input type="checkbox" name="remember" checked={remember} onChange={(e) => setRemember(e.target.checked)} disabled={disabled} />
              <span className="box" aria-hidden="true" />
              Don&rsquo;t ask again for 10 minutes on this device
            </label>
          )}
          {error && <p className="error tint" role="alert">{error}</p>}
          <footer>
            <button type="button" className="secondary" onClick={onClose} disabled={disabled}>Cancel</button>
            {withCode && <button type="submit" disabled={disabled || code.replace(/\s+/g, '').length !== 6}>{busy === 'code' ? 'Checking…' : 'Confirm with the code'}</button>}
          </footer>
        </form>
      </div>
    </div>
  );
}
