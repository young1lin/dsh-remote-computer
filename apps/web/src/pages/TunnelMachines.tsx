import { useEffect, useState, type MouseEvent } from 'react';
import { api, joinRefusal, messageOf, type MachineSummary } from '../api';
import { StatusDot } from '../Shell';

/** A date and time short enough for a row: "Dec 18, 9:07 PM". */
export function when(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
}

function rowState(machine: MachineSummary, remembered: boolean): { label: string; tone: string } {
  if (machine.pending) return { label: 'Waiting for your confirmation', tone: ' warn' };
  if (machine.expired) return { label: 'Expired', tone: ' danger' };
  if (!machine.online) return { label: 'Offline', tone: '' };
  return remembered ? { label: 'Ready', tone: ' ok' } : { label: 'Needs a code', tone: ' warn' };
}

/**
 * The machines this account may open through the Hub's page tunnel (GET /api/v0/machines): each row names the
 * machine and the end of its grant, and its state (owner rules of 2026-12-03 20:45 and 21:10):
 * "Ready" while a remembered proof is live, "Needs a code" otherwise (every Open then asks), "Offline" without
 * a live tunnel, "Expired" until the grant is renewed, and "Waiting for your confirmation" for a machine the
 * plugin just joined with a link of this account: it is not opened until the account compared the code and
 * confirmed it, which the row does itself (the Add page does the same with its ticket). The other actions that
 * need a fresh proof (Open, Renew, Revoke) go through the page's callbacks. The list is read on mount and again
 * whenever version changes (after one of those actions).
 */
export function TunnelMachines({ remembered, opening, version, onOpen, onRenew, onRevoke }: { remembered: boolean; opening: string | null; version: number; onOpen: (machine: MachineSummary) => void; onRenew: (machine: MachineSummary) => void; onRevoke: (machine: MachineSummary) => void }) {
  const [machines, setMachines] = useState<MachineSummary[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [rowBusy, setRowBusy] = useState<string | null>(null);
  const [answered, setAnswered] = useState(0);
  useEffect(() => {
    let cancelled = false;
    api
      .machines()
      .then((found) => {
        if (!cancelled) setMachines(found.machines);
      })
      .catch((caught) => {
        if (!cancelled) setError(messageOf(caught));
      });
    return () => {
      cancelled = true;
    };
  }, [version, answered]);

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
      setError(joinRefusal(caught));
    }
    setRowBusy(null);
    // The list again: a confirmed machine is a row to open, a rejected one is gone.
    setAnswered((count) => count + 1);
  }

  const heading = (
    <h2 id="tunnel-machines" className="grouptitle">Open a machine&rsquo;s DSH through the Hub</h2>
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
        <p className="muted">Loading…</p>
      </section>
    );
  }
  if (machines.length === 0) {
    return (
      <section className="group" aria-labelledby="tunnel-machines">
        {heading}
        <div className="card">
          <div className="empty">
            <p>This account has no machine yet.</p>
            <p className="muted">Add a machine to create a one-time link, then paste it into the Remote Computer plugin on that machine.</p>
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
          const { label: state, tone } = rowState(machine, remembered);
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
            <li key={machine.id} data-state={state}>
              <StatusDot state={machine.online && !pending ? 'ok' : 'off'} />
              {enterable ? <a className="rowtitle" href={machine.enter} onClick={follow}>{machine.name}</a> : <span className="rowtitle">{machine.name}</span>}
              <span className="rowmeta">
                {[
                  machine.expiresAtMs !== undefined && machine.expiresAtMs !== null ? `expires ${when(machine.expiresAtMs)}` : machine.expiresAtMs === null ? 'never expires' : null,
                  pending ? (machine.matchCode ? `code ${machine.matchCode}` : 'no code: its device key is no longer allowed') : null,
                ]
                  .filter((part): part is string => part !== null)
                  .join(' · ')}
              </span>
              <span className="rowactions">
                <span className={'state' + tone}>{state}</span>
                {pending && (
                  <>
                    <button type="button" className="small" disabled={busy || !machine.matchCode} onClick={() => void answer(machine, 'confirm')}>Confirm</button>
                    <button type="button" className="small danger" disabled={busy} onClick={() => void answer(machine, 'reject')}>Reject</button>
                  </>
                )}
                {enterable && (
                  <button type="button" className="small secondary" disabled={busy} onClick={() => onOpen(machine)}>
                    {opening === machine.id ? 'Opening…' : 'Open'}
                  </button>
                )}
                {machine.expired && (
                  <button type="button" className="small secondary" disabled={busy} onClick={() => onRenew(machine)}>Renew</button>
                )}
                {!pending && (
                  <button type="button" className="small secondary quiet" disabled={busy} onClick={() => onRevoke(machine)}>Revoke</button>
                )}
              </span>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
