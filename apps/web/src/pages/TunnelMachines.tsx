import { useEffect, useReducer, useState, type MouseEvent } from 'react';
import { api, joinRefusal, messageOf, type MachineSummary } from '../api';
import { getBus } from '../bus';
import { initialPresence, presenceReducer } from '../presence';
import { intlTag, translate, useLocale, useT, type Locale } from '../i18n';
import { StatusDot } from '../Shell';

/** A date and time short enough for a row: "Dec 18, 9:07 PM". */
export function when(ms: number, locale: Locale): string {
  return new Date(ms).toLocaleString(intlTag(locale), { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
}

/** A row's state: the key of its label and the tone of that label. */
const STATES = {
  pending: { key: 'machines.state_pending', tone: ' warn' },
  expired: { key: 'machines.state_expired', tone: ' danger' },
  offline: { key: 'machines.state_offline', tone: '' },
  ready: { key: 'machines.state_ready', tone: ' ok' },
  needs_code: { key: 'machines.state_needs_code', tone: ' warn' },
} as const;

function rowState(machine: MachineSummary, remembered: boolean): keyof typeof STATES {
  if (machine.pending) return 'pending';
  if (machine.expired) return 'expired';
  if (!machine.online) return 'offline';
  return remembered ? 'ready' : 'needs_code';
}

/**
 * The machines this account may open through the Hub's page tunnel (GET /api/v0/machines): each row names the
 * machine and the end of its grant, and its state (owner rules of 2026-12-03 20:45 and 21:10):
 * "Ready" while a remembered proof is live, "Needs a code" otherwise (every Open then asks), "Offline" without
 * a live tunnel, "Expired" until the grant is renewed, and "Waiting for your confirmation" for a machine the
 * plugin just joined with a link of this account: it is not opened until the account compared the code and
 * confirmed it, which the row does itself (the Add page does the same with its ticket). The other actions that
 * need a fresh proof (Open, Renew, Revoke) go through the page's callbacks. The list is read on mount and again
 * whenever version changes (after one of those actions); between reads the bus presence topic keeps it live
 * (event-bus T10): the snapshot replaces, the deltas merge by machine id, an invalidate re-pulls the REST list.
 */
export function TunnelMachines({ remembered, opening, version, onOpen, onRenew, onRevoke }: { remembered: boolean; opening: string | null; version: number; onOpen: (machine: MachineSummary) => void; onRenew: (machine: MachineSummary) => void; onRevoke: (machine: MachineSummary) => void }) {
  const t = useT();
  const locale = useLocale();
  const [presence, dispatch] = useReducer(presenceReducer, initialPresence);
  const [error, setError] = useState<string | null>(null);
  const [rowBusy, setRowBusy] = useState<string | null>(null);
  const [answered, setAnswered] = useState(0);
  useEffect(() => {
    let cancelled = false;
    api
      .machines()
      .then((found) => {
        if (!cancelled) dispatch({ type: 'rest', rows: found.machines });
      })
      .catch((caught) => {
        if (!cancelled) setError(messageOf(caught, t));
      });
    return () => {
      cancelled = true;
    };
  }, [version, answered]);

  // The live presence feed (event-bus T10): one subscription for the component's life; the reducer
  // merges the snapshot and the deltas, and bumps stale on an invalidate or a resync.
  useEffect(() => {
    return getBus().subscribe(['presence'], 'all', (delivery) => {
      switch (delivery.kind) {
        case 'snapshot-begin':
          dispatch({ type: 'snapshot-begin' });
          break;
        case 'snapshot-end':
          dispatch({ type: 'snapshot-end' });
          break;
        case 'event':
          dispatch({ type: 'delivery', event: delivery.event });
          break;
        case 'resync':
          dispatch({ type: 'resync' });
          break;
      }
    });
  }, []);
  useEffect(() => {
    if (presence.stale === 0) return;
    let cancelled = false;
    api
      .machines()
      .then((found) => {
        if (!cancelled) dispatch({ type: 'rest', rows: found.machines });
      })
      .catch(() => {
        // A failed re-pull keeps the rows the bus last gave; the next invalidate asks again.
      });
    return () => {
      cancelled = true;
    };
  }, [presence.stale]);
  const machines = presence.loaded ? presence.rows : null;

  // The answer to a joined machine from its row: the account compared the code and confirms, or rejects it. A row
  // without a code (its device key left the allowlist) can only be rejected.
  async function answer(machine: MachineSummary, decision: 'confirm' | 'reject') {
    const code = machine.matchCode;
    if (decision === 'confirm' && !code) return;
    setRowBusy(machine.id);
    setError(null);
    try {
      if (decision === 'confirm' && code) await api.joinConfirm({ machineId: machine.id, matchCode: code });
      else await api.joinReject({ machineId: machine.id });
    } catch (caught) {
      setError(joinRefusal(caught, t));
    }
    setRowBusy(null);
    // The list again: a confirmed machine is a row to open, a rejected one is gone.
    setAnswered((count) => count + 1);
  }

  const heading = (
    <h2 id="tunnel-machines" className="grouptitle">{t('machines.heading')}</h2>
  );
  if (error && machines === null) {
    return (
      <section className="group" aria-labelledby="tunnel-machines">
        {heading}
        <p className="error tint" role="alert">{error}</p>
      </section>
    );
  }
  if (!machines) {
    return (
      <section className="group" aria-labelledby="tunnel-machines">
        {heading}
        <p className="muted">{t('shell.loading')}</p>
      </section>
    );
  }
  if (machines.length === 0) {
    return (
      <section className="group" aria-labelledby="tunnel-machines">
        {heading}
        <div className="card">
          <div className="empty">
            <p>{t('machines.empty')}</p>
            <p className="muted">{t('machines.empty_hint')}</p>
          </div>
        </div>
      </section>
    );
  }
  return (
    <section className="group" aria-labelledby="tunnel-machines">
      {heading}
      {error && <p className="error tint" role="alert">{error}</p>}
      <ul className="card list">
        {machines.map((machine) => {
          const state = STATES[rowState(machine, remembered)];
          const pending = machine.pending === true;
          const enterable = machine.online && !!machine.enter && !pending && !machine.expired;
          // The name stays a link (a plain navigation works without the page's script); a plain click goes through
          // the page, so the proof is asked for before the browser leaves.
          const follow = (event: MouseEvent<HTMLAnchorElement>) => {
            if (event.button === 0 && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey) {
              event.preventDefault();
              onOpen(machine);
            }
          };
          const busy = rowBusy !== null || opening !== null;
          return (
            // data-state keeps the state's English name: it is there for a test or a style, not for the reader.
            <li key={machine.id} data-state={translate('en', state.key)}>
              <StatusDot state={machine.online && !pending ? 'ok' : 'off'} />
              {enterable ? <a className="rowtitle" href={machine.enter} onClick={follow}>{machine.name}</a> : <span className="rowtitle">{machine.name}</span>}
              <span className="rowmeta">
                {[
                  machine.expiresAtMs !== undefined && machine.expiresAtMs !== null ? t('machines.expires_on', { when: when(machine.expiresAtMs, locale) }) : machine.expiresAtMs === null ? t('machines.never_expires') : null,
                  pending ? (machine.matchCode ? t('machines.code', { code: machine.matchCode }) : t('machines.no_code')) : null,
                ]
                  .filter((part): part is string => part !== null)
                  .join(' · ')}
              </span>
              <span className="rowactions">
                <span className={'state' + state.tone}>{t(state.key)}</span>
                {pending && (
                  <>
                    <button type="button" className="small" disabled={busy || !machine.matchCode} onClick={() => void answer(machine, 'confirm')}>{t('machines.confirm')}</button>
                    <button type="button" className="small danger" disabled={busy} onClick={() => void answer(machine, 'reject')}>{t('machines.reject')}</button>
                  </>
                )}
                {enterable && (
                  <button type="button" className="small secondary" disabled={busy} onClick={() => onOpen(machine)}>
                    {opening === machine.id ? t('machines.opening') : t('machines.open')}
                  </button>
                )}
                {machine.expired && (
                  <button type="button" className="small secondary" disabled={busy} onClick={() => onRenew(machine)}>{t('machines.renew')}</button>
                )}
                {!pending && (
                  <button type="button" className="small secondary quiet" disabled={busy} onClick={() => onRevoke(machine)}>{t('machines.revoke')}</button>
                )}
              </span>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
