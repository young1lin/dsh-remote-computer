import { useEffect, useState } from 'react';
import { api, messageOf, type TrafficCounters, type TrafficPeriod, type TrafficRow } from '../api';
import { SumCard } from '../components/SumCard';
import { TrendChart } from '../components/TrendChart';
import { useT } from '../i18n';
import type { Session } from '../session';
import { formatBytes, tzOffsetEast } from '../traffic';
import type { Transport } from '../transport';
import { LoopbackBadge, Shell } from '../Shell';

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
 * The Traffic page (2026-12-07, administrators only; the designs docs/designs/hub-traffic-2026-12-07.md and
 * hub-event-bus-2026-12-07.md section 6, T11): the cumulative bytes each account used on each machine, counted
 * on both hops, with per-account and per-machine rollups, the period's cards (today, this month, all time) and
 * the zero-filled trend (24 h hourly for today, 30 d daily otherwise). The cross-account monitor stays REST
 * pull (owner decision D4): it NEVER subscribes the bus. The pull runs on load, on Refresh, on a period change
 * and on a slow 30 s auto-refresh that pauses while the tab is hidden (the ten-second poll is retired).
 */
export function AdminTrafficPage({ transport, session, onSignedOut }: { transport: Transport; session: Extract<Session, { state: 'signed-in' }>; onSignedOut: () => void }) {
  const whoami = session.whoami;
  const [data, setData] = useState<Awaited<ReturnType<typeof api.adminTraffic>> | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [reload, setReload] = useState(0);
  const [period, setPeriod] = useState<TrafficPeriod>('today');
  const t = useT();

  useEffect(() => {
    let live = true;
    api
      .adminTraffic({ period, tzOffset: tzOffsetEast() })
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
  }, [reload, period]);

  // The slow auto-refresh: 30 s while visible, none while hidden (D7: a hidden tab costs nothing).
  useEffect(() => {
    let timer: number | null = null;
    const stop = () => {
      if (timer !== null) {
        window.clearInterval(timer);
        timer = null;
      }
    };
    const start = () => {
      if (timer === null && !document.hidden) timer = window.setInterval(() => setReload((count) => count + 1), 30000);
    };
    const onVisibility = () => {
      if (document.hidden) stop();
      else {
        start();
        setReload((count) => count + 1);
      }
    };
    document.addEventListener('visibilitychange', onVisibility);
    start();
    return () => {
      stop();
      document.removeEventListener('visibilitychange', onVisibility);
    };
  }, []);

  const hourly = period === 'today';
  return (
    <Shell
      page="traffic"
      session={whoami}
      transport={transport}
      onSignedOut={onSignedOut}
      title={t('traffic.title')}
      intro={<>{t('traffic.intro')} {t('traffic.auto_hint')} <LoopbackBadge transport={transport} /></>}
      actions={
        <button type="button" className="secondary" disabled={data === null && error === null} onClick={() => setReload((count) => count + 1)}>
          {t('traffic.refresh')}
        </button>
      }
    >
      {error && <p className="error tint" role="alert">{error}</p>}
      <div className="filters">
        <label>
          {t('traffic.period_label')}
          <select value={period} onChange={(event) => setPeriod(event.target.value as TrafficPeriod)}>
            <option value="today">{t('traffic.period_today')}</option>
            <option value="month">{t('traffic.period_month')}</option>
            <option value="all">{t('traffic.period_all')}</option>
          </select>
        </label>
      </div>
      {data === null ? (
        !error && <p className="muted">{t('shell.loading')}</p>
      ) : (
        <>
          <section className="group" aria-labelledby="traffic-cards">
            <h2 id="traffic-cards" className="grouptitle">{t('traffic.title')}</h2>
            <div className="sumcards">
              <SumCard title={t('usage.today')} counters={data.today} selected={period === 'today'} />
              <SumCard title={t('usage.month')} counters={data.month} selected={period === 'month'} />
              <SumCard title={t('usage.all_time')} counters={data.total} selected={period === 'all'} />
            </div>
          </section>
          <section className="group" aria-labelledby="traffic-trend">
            <h2 id="traffic-trend" className="grouptitle">{hourly ? t('traffic.trend_hourly') : t('traffic.trend_daily')}</h2>
            <TrendChart points={hourly ? data.trend.hourly : data.trend.daily} hourly={hourly} label={hourly ? t('traffic.trend_hourly') : t('traffic.trend_daily')} />
          </section>
          {data.rows.length === 0 ? (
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
        </>
      )}
    </Shell>
  );
}
