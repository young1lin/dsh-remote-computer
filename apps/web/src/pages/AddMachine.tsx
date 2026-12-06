import { useEffect, useRef, useState, type FormEvent } from 'react';
import { api, joinRefusal, LIFETIMES, messageOf, type JoinTicket, type MachineDays, type MachineSummary } from '../api';
import type { Session } from '../session';
import type { Transport } from '../transport';
import { Brand, LoopbackBadge, Shell } from '../Shell';
import { LifetimeField } from './LifetimeField';

// The way a machine joins (owner decision of 2026-12-03 19:45: one link): the account names what it may do
// on the machine and, optionally, a name, and the Hub answers a join ticket once (15 minutes, one use) with the
// link for the Remote Computer plugin on that machine, for the lifetime the account chose (owner rule of
// 2026-12-03 21:10: 7, 30, 90, 365 days or never). While the link is shown the page watches the machine list for
// the machine that joined with it (the pending row with the ticket's joinId); its six-digit code binds the ticket
// and that machine's device key (Q5 of the 2026-12-04 flow review), so it appears only then, and the plugin shows
// the same digits only on the machine that took the ticket. The account compares and confirms or rejects. The
// ticket lives in this page's state only: it is not logged, not stored and not put in an address bar; a link opened
// in a browser (/add#ticket=...) is taken out of the address bar at once and answered by a page that says where the
// link goes (PluginLinkPage, no call to the Hub).

/** Whether the browser was opened with a join link: read once at load, then the link is stripped from the address
 *  bar. Nothing of the link is kept: it is for the plugin, and the page only says so. */
export function takeJoinLink(location: { hash: string; pathname: string; search: string }, history: History): boolean {
  if (!location.hash.startsWith('#ticket=')) return false;
  history.replaceState(history.state, '', location.pathname + location.search);
  return true;
}

/** The page for a browser that opened a join link: the link is for the plugin on that machine. */
export function PluginLinkPage() {
  return (
    <main className="shell auth">
      <div className="authinner">
        <Brand />
        <section className="panel">
          <div className="panelhead">
            <h1>This link is for the plugin</h1>
          </div>
          <div className="panelbody">
            <p>On the machine, open DSH &rarr; Remote Computer and paste this whole link there.</p>
            <p className="muted">Once it has joined, the plugin shows a matching code; confirm the machine on the Hub&apos;s add-machine page only if it shows the same code.</p>
          </div>
        </section>
      </div>
    </main>
  );
}

function when(ms: number): string {
  return new Date(ms).toLocaleTimeString();
}

function lifetimeLabel(days: MachineDays): string {
  return (LIFETIMES.find((option) => option.value === days) ?? LIFETIMES[2]!).label.toLowerCase();
}

export function AddMachinePage({ transport, session, onSignedOut }: { transport: Transport; session: Extract<Session, { state: 'signed-in' }>; onSignedOut: () => void }) {
  const [days, setDays] = useState<MachineDays>(90);
  const [name, setName] = useState('');
  const [ticket, setTicket] = useState<JoinTicket | null>(null);
  const [joined, setJoined] = useState<MachineSummary | null>(null);
  const [over, setOver] = useState(false);
  const [settled, setSettled] = useState<'confirmed' | 'rejected' | null>(null);
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState<null | 'ok' | 'failed'>(null);
  const [error, setError] = useState<string | null>(null);
  const linkRef = useRef<HTMLElement>(null);

  useEffect(() => {
    if (copied !== 'ok') return;
    const timer = setTimeout(() => setCopied(null), 2000);
    return () => clearTimeout(timer);
  }, [copied]);

  // While the link is shown, the list is read every two seconds for the machine that joined with it (owner rule of
  // 2026-12-03 21:10): the pending row with this ticket's joinId. The looks end when it joins, the link runs out,
  // the account answered, or the page is left.
  useEffect(() => {
    if (!ticket || joined || settled || over) return;
    let cancelled = false;
    const look = async () => {
      if (Date.now() > ticket.expiresAt) {
        setOver(true);
        return;
      }
      try {
        const found = await api.machines();
        if (cancelled) return;
        const row = found.machines.find((machine) => machine.pending && machine.joinId === ticket.joinId);
        if (row) setJoined(row);
      } catch {
        // A look that failed changes nothing; the next one looks again.
      }
    };
    const timer = setInterval(() => void look(), 2000);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [ticket, joined, settled, over]);

  function reset() {
    setTicket(null);
    setJoined(null);
    setOver(false);
    setSettled(null);
    setCopied(null);
    setError(null);
  }

  async function issue(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const label = name.trim();
      setTicket(await api.machinesJoin({ days, ...(label ? { name: label } : {}) }));
      setCopied(null);
    } catch (caught) {
      setError(messageOf(caught));
    } finally {
      setBusy(false);
    }
  }

  // The account compared the code with the plugin and answers the join (the ticket of this page names the machine).
  // The code sent is the one this page shows: the Hub checks it against the ticket and the joined device's key.
  async function answer(decision: 'confirm' | 'reject') {
    if (!ticket) return;
    const code = joined?.matchCode;
    if (decision === 'confirm' && !code) return;
    setBusy(true);
    setError(null);
    try {
      if (decision === 'confirm' && code) await api.joinConfirm({ ticket: ticket.ticket, matchCode: code });
      else await api.joinReject({ ticket: ticket.ticket });
      setSettled(decision === 'confirm' ? 'confirmed' : 'rejected');
    } catch (caught) {
      setError(joinRefusal(caught));
    }
    setBusy(false);
  }

  // The clipboard, or where it is refused (no secure context, no permission) the link selected for a copy by hand.
  async function copy() {
    if (!ticket) return;
    try {
      await navigator.clipboard.writeText(ticket.url);
      setCopied('ok');
    } catch {
      const node = linkRef.current;
      if (node) {
        const range = document.createRange();
        range.selectNodeContents(node);
        const selection = window.getSelection();
        selection?.removeAllRanges();
        selection?.addRange(range);
      }
      setCopied(document.execCommand('copy') ? 'ok' : 'failed');
    }
  }

  return (
    <Shell page="add" session={session.whoami} transport={transport} onSignedOut={onSignedOut} title="Add a machine" intro={<>A one-time link for the Remote Computer plugin on that machine. <LoopbackBadge transport={transport} /></>}>
      {error && <p className="error tint" role="alert">{error}</p>}
      {ticket && settled === 'confirmed' && (
        <section className="group" aria-labelledby="add-machine-answer">
          <h2 id="add-machine-answer" className="grouptitle">Join link</h2>
          <div className="card">
            <div className="cardbody">
              <p className="notice" role="status">{joined?.name ?? 'The machine'} is confirmed. Its grant lasts {lifetimeLabel(days)}.</p>
              <footer>
                <a className="button secondary" href="/machines">Go to Machines</a>
                <button type="button" className="secondary" onClick={reset}>Create another link</button>
              </footer>
            </div>
          </div>
        </section>
      )}
      {ticket && settled === 'rejected' && (
        <section className="group" aria-labelledby="add-machine-answer">
          <h2 id="add-machine-answer" className="grouptitle">Join link</h2>
          <div className="card">
            <div className="cardbody">
              <p className="notice" role="status">The join was rejected. The machine is not on this account.</p>
              <footer>
                <button type="button" className="secondary" onClick={reset}>Create another link</button>
              </footer>
            </div>
          </div>
        </section>
      )}
      {ticket && !settled && (
        <section className="group" aria-labelledby="add-machine-link">
          <h2 id="add-machine-link" className="grouptitle">Join link</h2>
          <div className="card">
            <div className="cardbody">
              <p>One use, expires in 15 minutes (at {when(ticket.expiresAt)}); the grant lasts {lifetimeLabel(days)}. Paste it into the Remote Computer plugin on that machine.</p>
              <div className="joinlink">
                <code ref={linkRef}>{ticket.url}</code>
                <button type="button" className="small secondary" onClick={() => void copy()}>Copy</button>
              </div>
              {copied === 'ok' && <p className="muted" role="status">Copied to the clipboard.</p>}
              {copied === 'failed' && <p className="muted" role="status">The link is selected: copy it with Ctrl+C.</p>}
              <div className="match">
                <p className="grouptitle">Matching code</p>
                {joined?.matchCode ? (
                  <>
                    <p className="matchcode" data-testid="join-match-code">{joined.matchCode}</p>
                    <p className="muted">Of this link and the machine that took it &mdash; the plugin on your machine must show the same code.</p>
                  </>
                ) : joined ? (
                  <p className="muted">The machine that took this link is no longer on the device allowlist: reject the join.</p>
                ) : (
                  <p className="muted">It appears here once a machine has joined with this link; the plugin shows it too.</p>
                )}
              </div>
              {joined && (
                <div className="joinanswer">
                  <p>{joined.name} joined. Confirm only if the plugin on your machine shows the same code.</p>
                  <footer>
                    <button type="button" disabled={busy || !joined.matchCode} onClick={() => void answer('confirm')}>Confirm</button>
                    <button type="button" className="danger" disabled={busy} onClick={() => void answer('reject')}>Reject</button>
                  </footer>
                </div>
              )}
              {!joined && over && (
                <div className="joinanswer">
                  <p role="status">The 15 minutes are over; create a new link.</p>
                  <footer>
                    <button type="button" className="secondary" onClick={reset}>Create another link</button>
                  </footer>
                </div>
              )}
              {!joined && !over && (
                <footer>
                  <button type="button" className="secondary" onClick={reset}>Create another link</button>
                </footer>
              )}
            </div>
          </div>
        </section>
      )}
      {!ticket && (
        <section className="group" aria-labelledby="add-machine-form">
          <h2 id="add-machine-form" className="grouptitle">The machine</h2>
          <form className="card cardbody" onSubmit={(event) => void issue(event)}>
            <label>
              Name (optional)
              <input name="name" maxLength={256} value={name} onChange={(e) => setName(e.target.value)} placeholder="Laptop" disabled={busy} />
            </label>
            <LifetimeField value={days} onChange={setDays} disabled={busy} />
            <footer>
              <button type="submit" disabled={busy}>{busy ? 'Creating…' : 'Create a join link'}</button>
            </footer>
          </form>
        </section>
      )}
    </Shell>
  );
}
