import { HubLink } from '../navigation';
import { useEffect, useRef, useState, type FormEvent } from 'react';
import { api, joinRefusal, messageOf, type JoinTicket, type MachineDays, type MachineSummary } from '../api';
import { getBus } from '../bus';
import { rowToSummary, summaryFromJoined } from '../presence';
import type { Session } from '../session';
import { intlTag, useLocale, useT, type Locale } from '../i18n';
import type { Transport } from '../transport';
import { Brand, LoopbackBadge, Shell } from '../Shell';
import { LifetimeField, lifetimeLabel } from './LifetimeField';

// The way a machine joins (owner decision of 2026-12-03 19:45: one link): the account names what it may do
// on the machine and, optionally, a name, and the Hub answers a join ticket once (15 minutes, one use) with the
// link for the Remote Computer plugin on that machine, for the lifetime the account chose (owner rule of
// 2026-12-03 21:10: 7, 30, 90, 365 days or never). While the link is shown the page watches the bus presence feed
// for the machine that joined with it (the pending row with the ticket's joinId, event-bus T10); its six-digit code binds the ticket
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
  const t = useT();
  return (
    <main className="shell auth">
      <div className="authinner">
        <Brand />
        <section className="panel">
          <div className="panelhead">
            <h1>{t('add.link_title')}</h1>
          </div>
          <div className="panelbody">
            <p>{t('add.link_body')}</p>
            <p className="muted">{t('add.link_hint')}</p>
          </div>
        </section>
      </div>
    </main>
  );
}

function when(ms: number, locale: Locale): string {
  return new Date(ms).toLocaleTimeString(intlTag(locale));
}

export function AddMachinePage({ transport, session, onSignedOut }: { transport: Transport; session: Extract<Session, { state: 'signed-in' }>; onSignedOut: () => void }) {
  const t = useT();
  const locale = useLocale();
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

  const joinedRef = useRef<MachineSummary | null>(joined);
  joinedRef.current = joined;

  // While the link is shown, the bus presence topic watches for the machine that joined with it
  // (event-bus T10, replacing the two-second list poll; owner rule of 2026-12-03 21:10): the pending
  // row whose joinId is this ticket's. The snapshot covers a join that landed before the subscribe
  // (or during a reconnect), the joined delta one after it. Once joined, an invalidate of that
  // machine re-reads its row (the allowlist may have changed the code), and a rejection or removal
  // elsewhere clears it. The watch ends when the account answered, the link ran out, or the page is left.
  useEffect(() => {
    if (!ticket || settled || over) return;
    return getBus().subscribe(['presence'], 'all', (delivery) => {
      if (delivery.kind !== 'event') return;
      const event = delivery.event;
      const current = joinedRef.current;
      if (current === null) {
        if (event.t === 'machine.joined' && event.joinId === ticket.joinId) setJoined(summaryFromJoined(event));
        else if (event.t === 'machine.row' && event.row.pending && event.row.joinId === ticket.joinId) setJoined(rowToSummary(event.row));
        return;
      }
      if (event.t === 'presence.invalidate' && event.machineId === current.id) {
        api
          .machines()
          .then((found) => {
            const row = found.machines.find((machine) => machine.pending && machine.joinId === ticket.joinId);
            if (row) setJoined(row);
          })
          .catch(() => {
            // A failed re-read keeps the row the bus last gave.
          });
      } else if ((event.t === 'machine.rejected' || event.t === 'machine.removed' || event.t === 'machine.left') && event.machineId === current.id) {
        setJoined(null);
      }
    });
  }, [ticket, settled, over]);

  // The link's own end: one timeout at the ticket's expiry (what the poll's clock check did, once).
  useEffect(() => {
    if (!ticket || joined || settled || over) return;
    const remaining = ticket.expiresAt - Date.now();
    if (remaining <= 0) {
      setOver(true);
      return;
    }
    const timer = setTimeout(() => setOver(true), remaining);
    return () => clearTimeout(timer);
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
      setError(messageOf(caught, t));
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
      setError(joinRefusal(caught, t));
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
    <Shell page="machines" session={session.whoami} transport={transport} onSignedOut={onSignedOut} title={t('add.title')} intro={<>{t('add.intro')} <LoopbackBadge transport={transport} /></>}>
      {error && <p className="error tint" role="alert">{error}</p>}
      {ticket && settled === 'confirmed' && (
        <section className="group" aria-labelledby="add-machine-answer">
          <h2 id="add-machine-answer" className="grouptitle">{t('add.join_link')}</h2>
          <div className="card">
            <div className="cardbody">
              <p className="notice" role="status">{t('add.confirmed', { machine: joined?.name ?? t('add.the_machine'), lifetime: lifetimeLabel(days, t) })}</p>
              <footer>
                <HubLink className="button secondary" href="/machines">{t('add.go_to_machines')}</HubLink>
                <button type="button" className="secondary" onClick={reset}>{t('add.create_another')}</button>
              </footer>
            </div>
          </div>
        </section>
      )}
      {ticket && settled === 'rejected' && (
        <section className="group" aria-labelledby="add-machine-answer">
          <h2 id="add-machine-answer" className="grouptitle">{t('add.join_link')}</h2>
          <div className="card">
            <div className="cardbody">
              <p className="notice" role="status">{t('add.rejected')}</p>
              <footer>
                <button type="button" className="secondary" onClick={reset}>{t('add.create_another')}</button>
              </footer>
            </div>
          </div>
        </section>
      )}
      {ticket && !settled && (
        <section className="group" aria-labelledby="add-machine-link">
          <h2 id="add-machine-link" className="grouptitle">{t('add.join_link')}</h2>
          <div className="card">
            <div className="cardbody">
              <p>{t('add.link_intro', { time: when(ticket.expiresAt, locale), lifetime: lifetimeLabel(days, t) })}</p>
              <div className="joinlink">
                <code ref={linkRef}>{ticket.url}</code>
                <button type="button" className="small secondary" onClick={() => void copy()}>{t('add.copy')}</button>
              </div>
              {copied === 'ok' && <p className="muted" role="status">{t('add.copied')}</p>}
              {copied === 'failed' && <p className="muted" role="status">{t('add.copy_failed')}</p>}
              <div className="match">
                <p className="grouptitle">{t('add.matching_code')}</p>
                {joined?.matchCode ? (
                  <>
                    <p className="matchcode" data-testid="join-match-code">{joined.matchCode}</p>
                    <p className="muted">{t('add.code_hint')}</p>
                  </>
                ) : joined ? (
                  <p className="muted">{t('add.code_allowlist')}</p>
                ) : (
                  <p className="muted">{t('add.code_wait')}</p>
                )}
              </div>
              {joined && (
                <div className="joinanswer">
                  <p>{t('add.joined', { machine: joined.name })}</p>
                  <footer>
                    <button type="button" disabled={busy || !joined.matchCode} onClick={() => void answer('confirm')}>{t('machines.confirm')}</button>
                    <button type="button" className="danger" disabled={busy} onClick={() => void answer('reject')}>{t('machines.reject')}</button>
                  </footer>
                </div>
              )}
              {!joined && over && (
                <div className="joinanswer">
                  <p role="status">{t('add.link_expired')}</p>
                  <footer>
                    <button type="button" className="secondary" onClick={reset}>{t('add.create_another')}</button>
                  </footer>
                </div>
              )}
              {!joined && !over && (
                <footer>
                  <button type="button" className="secondary" onClick={reset}>{t('add.create_another')}</button>
                </footer>
              )}
            </div>
          </div>
        </section>
      )}
      {!ticket && (
        <section className="group" aria-labelledby="add-machine-form">
          <h2 id="add-machine-form" className="grouptitle">{t('add.the_machine')}</h2>
          <form className="card cardbody" onSubmit={(event) => void issue(event)}>
            <label>
              {t('add.name_label')}
              <input name="name" maxLength={256} value={name} onChange={(e) => setName(e.target.value)} placeholder={t('add.name_placeholder')} disabled={busy} />
            </label>
            <LifetimeField value={days} onChange={setDays} disabled={busy} />
            <footer>
              <button type="submit" disabled={busy}>{busy ? t('add.creating') : t('add.create')}</button>
            </footer>
          </form>
        </section>
      )}
    </Shell>
  );
}
