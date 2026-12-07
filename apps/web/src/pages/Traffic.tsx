import { useEffect, useState } from 'react';
import { api, messageOf, type TrafficCounters, type TrafficRow } from '../api';
import { useT } from '../i18n';
import type { Session } from '../session';
import type { Transport } from '../transport';
import { LoopbackBadge, Shell } from '../Shell';

/** Bytes in human units (1024-based): the exact byte count stays in the cell's title. */
function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let value = n;
  let unit = -1;
  do {
    value /= 1024;
    unit += 1;
  } while (value >= 1024 && unit < units.length - 1);
  return `${value >= 100 ? value.toFixed(0) : value.toFixed(1)} ${units[unit]}`;
}

/** A byte cell: the human figure over the exact count as its title. */
function ByteCell({ n, total }: { n: number; total?: boolean }) {
  return <td className={total ? 'total' : undefined} title={`${n} B`}>{formatBytes(n)}</td>;
}

/** The six counters and the wire total of one row, in the table's fixed column order. */
function CounterCells({ c }: { c: TrafficCounters }) {
  return (
    <>
      <ByteCell n={c.browserWireIn} />
      <ByteCell n={c.browserWireOut} />
      <ByteCell n={c.browserOrigIn} />
      <ByteCell n={c.browserOrigOut} />
      <ByteCell n={c.tunnelIn} />
      <ByteCell n={c.tunnelOut} />
      <ByteCell n={c.total} total />
    </>
  );
}

function CounterHead() {
  const t = useT();
  return (
    <>
      <th>{t('traffic.browser_in')}</th>
      <th>{t('traffic.browser_out')}</th>
      <th>{t('traffic.orig_in')}</th>
      <th>{t('traffic.orig_out')}</th>
      <th>{t('traffic.tunnel_in')}</th>
      <th>{t('traffic.tunnel_out')}</th>
      <th>{t('traffic.total')}</th>
    </>
  );
}

/**
 * The Traffic page (2026-12-07, administrators only; the design docs/designs/hub-traffic-2026-12-07.md): the
 * cumulative bytes each account used on each machine, counted on both hops (the browser's compressed wire bytes
 * and original message bytes, and the gate tunnel's payload bytes), with per-account and per-machine rollups.
 * The totals persist on the Hub; the page reloads them every ten seconds and on Refresh.
 */
export function AdminTrafficPage({ transport, session, onSignedOut }: { transport: Transport; session: Extract<Session, { state: 'signed-in' }>; onSignedOut: () => void }) {
  const whoami = session.whoami;
  const [data, setData] = useState<Awaited<ReturnType<typeof api.adminTraffic>> | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [reload, setReload] = useState(0);
  const t = useT();

  useEffect(() => {
    let live = true;
    api
      .adminTraffic()
      .then((view) => {
        if (live) {
          setData(view);
          setError(null);
        }
      })
      .catch((caught) => {
        if (live) setError(messageOf(caught, t));
      });
    return () => {
      live = false;
    };
  }, [reload]);

  useEffect(() => {
    const timer = setInterval(() => setReload((count) => count + 1), 10000);
    return () => clearInterval(timer);
  }, []);

  return (
    <Shell
      page="traffic"
      session={whoami}
      transport={transport}
      onSignedOut={onSignedOut}
      title={t('traffic.title')}
      intro={<>{t('traffic.intro')} <LoopbackBadge transport={transport} /></>}
      actions={
        <button type="button" className="secondary" disabled={data === null && error === null} onClick={() => setReload((count) => count + 1)}>
          {t('traffic.refresh')}
        </button>
      }
    >
      {error && <p className="error tint" role="alert">{error}</p>}
      {data === null ? (
        !error && <p className="muted">{t('shell.loading')}</p>
      ) : data.rows.length === 0 ? (
        <p className="muted">{t('traffic.empty')}</p>
      ) : (
        <>
          <p className="muted">{t('traffic.hint')}</p>
          <div className="group">
            <h3 className="grouptitle">{t('traffic.by_account')}</h3>
            <div className="tablewrap">
              <table className="traffic">
                <thead><tr><th className="name">{t('traffic.account')}</th><CounterHead /></tr></thead>
                <tbody>
                  {data.byAccount.map((row) => (
                    <tr key={row.accountId}><td className="name">{row.accountName}</td><CounterCells c={row} /></tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
          <div className="group">
            <h3 className="grouptitle">{t('traffic.by_machine')}</h3>
            <div className="tablewrap">
              <table className="traffic">
                <thead><tr><th className="name">{t('traffic.machine')}</th><CounterHead /></tr></thead>
                <tbody>
                  {data.byMachine.map((row) => (
                    <tr key={row.machineId}><td className="name">{row.machineName}</td><CounterCells c={row} /></tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
          <div className="group">
            <h3 className="grouptitle">{t('traffic.detail')}</h3>
            <div className="tablewrap">
              <table className="traffic">
                <thead><tr><th className="name">{t('traffic.account')}</th><th className="name">{t('traffic.machine')}</th><CounterHead /></tr></thead>
                <tbody>
                  {data.rows.map((row: TrafficRow) => (
                    <tr key={`${row.accountId}/${row.machineId}`}>
                      <td className="name">{row.accountName}</td>
                      <td className="name" title={row.machineId}>{row.machineName}</td>
                      <CounterCells c={row} />
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        </>
      )}
    </Shell>
  );
}