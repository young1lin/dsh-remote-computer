import { useEffect, useRef, useState } from 'react';
import { api, messageOf, type AccountView } from '../api';
import { ACTIVITY_GROUPS, byDay, describe, isWarning, localTime, type ActivityGroup, type ActivityPage, type ActivityRecord } from '../activity';
import type { Session } from '../session';
import type { Transport } from '../transport';
import { LoopbackBadge, Shell } from '../Shell';

/** Records per request; the Hub caps a page at 200. */
const PAGE = 50;
/** Sign-in security shows a short list first. */
const OWN_PAGE = 20;

/** The records grouped by day, each a sentence over its time and, where the reader may see it, the address. */
function ActivityList({ records, empty }: { records: ActivityRecord[]; empty: string }) {
  if (records.length === 0) return <p className="muted">{empty}</p>;
  return (
    <>
      {byDay(records).map((day) => (
        <div key={day.day + day.records[0].id} className="group">
          <h3 className="grouptitle">{day.day}</h3>
          <ul className="card list activity">
            {day.records.map((record) => (
              <li key={record.id} className={isWarning(record) ? 'warn' : undefined} title={record.machineId ?? undefined}>
                <span className="rowtitle">{describe(record)}</span>
                <span className="rowmeta">{[localTime(record.atMs), record.ip].filter(Boolean).join(' · ')}</span>
              </li>
            ))}
          </ul>
        </div>
      ))}
    </>
  );
}

/**
 * Pages through one list of records: the first page whenever `load` changes (a new filter), the next ones on
 * "Load more". An answer for a list that is no longer shown is dropped, so a slow page cannot land under new filters.
 */
function usePagedActivity(load: (before: number | null) => Promise<ActivityPage>, key: string) {
  const [records, setRecords] = useState<ActivityRecord[] | null>(null);
  const [next, setNext] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const generation = useRef(0);

  useEffect(() => {
    const mine = ++generation.current;
    setRecords(null);
    setNext(null);
    setError(null);
    load(null)
      .then((page) => {
        if (mine !== generation.current) return;
        setRecords(page.events);
        setNext(page.next);
      })
      .catch((caught) => {
        if (mine === generation.current) setError(messageOf(caught));
      });
    // `key` names the list; `load` is a new closure on every render, so it is not a dependency.
  }, [key]);

  async function more() {
    if (next === null || busy) return;
    const mine = generation.current;
    setBusy(true);
    try {
      const page = await load(next);
      if (mine === generation.current) {
        setRecords((shown) => [...(shown ?? []), ...page.events]);
        setNext(page.next);
      }
    } catch (caught) {
      if (mine === generation.current) setError(messageOf(caught));
    }
    setBusy(false);
  }

  return { records, next, busy, error, more };
}

function MoreButton({ paged }: { paged: ReturnType<typeof usePagedActivity> }) {
  if (paged.next === null) return null;
  return (
    <div>
      <button type="button" className="secondary small" disabled={paged.busy} onClick={() => void paged.more()}>
        {paged.busy ? 'Loading…' : 'Load more'}
      </button>
    </div>
  );
}

/**
 * The Activity page (2026-12-06, administrators only; owner decision: administrators see every record, a member
 * only its own on Sign-in security): the Hub's audit trail, newest first, narrowed by group, account or machine.
 * The machine filter offers the machines the loaded records name, so a machine another account added is reachable.
 */
export function AdminActivityPage({ transport, session, onSignedOut }: { transport: Transport; session: Extract<Session, { state: 'signed-in' }>; onSignedOut: () => void }) {
  const whoami = session.whoami;
  const [group, setGroup] = useState<ActivityGroup | ''>('');
  const [account, setAccount] = useState<number | null>(null);
  const [machine, setMachine] = useState<string | null>(null);
  const [accounts, setAccounts] = useState<AccountView[]>([]);
  const [machines, setMachines] = useState<Map<string, string>>(new Map());
  const [reload, setReload] = useState(0);

  useEffect(() => {
    api
      .adminAccounts()
      .then((list) => setAccounts(list.accounts))
      .catch(() => setAccounts([]));
  }, []);

  const paged = usePagedActivity(
    (before) => api.adminActivity({ kind: group || null, account, machine, before, limit: PAGE }),
    [group, account ?? '', machine ?? '', reload].join('|'),
  );

  // Every machine a loaded record names stays in the machine filter, by its latest label.
  useEffect(() => {
    if (!paged.records) return;
    setMachines((known) => {
      const seen = new Map(known);
      for (const record of paged.records ?? []) {
        if (record.machineId && !seen.has(record.machineId)) seen.set(record.machineId, record.machineLabel || record.machineId);
      }
      return seen.size === known.size ? known : seen;
    });
  }, [paged.records]);

  return (
    <Shell
      page="activity"
      session={whoami}
      transport={transport}
      onSignedOut={onSignedOut}
      title="Activity"
      intro={<>What happened on this Hub: invitations, account changes, machines added, sign-ins and connections. <LoopbackBadge transport={transport} /></>}
      actions={
        <button type="button" className="secondary" disabled={paged.records === null && paged.error === null} onClick={() => setReload((count) => count + 1)}>
          Refresh
        </button>
      }
    >
      <div className="filters">
        <label>
          Show
          <select value={group} onChange={(event) => setGroup(event.target.value as ActivityGroup | '')}>
            <option value="">Everything</option>
            {ACTIVITY_GROUPS.map((option) => (
              <option key={option.value} value={option.value}>{option.label}</option>
            ))}
          </select>
        </label>
        <label>
          Account
          <select value={account ?? ''} onChange={(event) => setAccount(event.target.value === '' ? null : Number(event.target.value))}>
            <option value="">Every account</option>
            {accounts.map((one) => (
              <option key={one.id} value={one.id}>{one.name}</option>
            ))}
          </select>
        </label>
        <label>
          Machine
          <select value={machine ?? ''} onChange={(event) => setMachine(event.target.value === '' ? null : event.target.value)}>
            <option value="">Every machine</option>
            {[...machines].map(([id, label]) => (
              <option key={id} value={id}>{label === id ? id : `${label} (${id})`}</option>
            ))}
          </select>
        </label>
      </div>

      {paged.error && <p className="error tint" role="alert">{paged.error}</p>}
      {paged.records === null ? (
        !paged.error && <p className="muted">Loading…</p>
      ) : (
        <ActivityList records={paged.records} empty="Nothing recorded matches." />
      )}
      <MoreButton paged={paged} />
    </Shell>
  );
}

/**
 * The account's own records on Sign-in security (2026-12-06): its sign-ins and refused attempts, the changes to it,
 * its invitations, the machines it added, and the connections of the machines it may open. Addresses are those of
 * the account's own actions and of refused sign-ins; the Hub leaves out the others'.
 */
export function RecentActivity() {
  const paged = usePagedActivity((before) => api.ownActivity({ before, limit: OWN_PAGE }), 'own');
  return (
    <section className="group" aria-labelledby="security-activity">
      <h2 id="security-activity" className="grouptitle">Recent activity</h2>
      <p className="muted">Your sign-ins, the changes to your account and the connections of the machines you can open. The Hub keeps them for a year unless its operator set otherwise.</p>
      {paged.error && <p className="error tint" role="alert">{paged.error}</p>}
      {paged.records === null ? !paged.error && <p className="muted">Loading…</p> : <ActivityList records={paged.records} empty="Nothing recorded yet." />}
      <MoreButton paged={paged} />
    </section>
  );
}
