// The usage page (design docs/designs/hub-event-bus-2026-12-07.md Q4/Q5, T9): the account's OWN
// live ECG (the bus traffic topic) and its daily/monthly/lifetime cards, pulled from
// GET /api/v0/account/traffic (member, locked_session). The pull runs on load, on Refresh and on
// a slow 30 s auto-refresh that pauses while the tab is hidden; the live rate itself is push.
import { useEffect, useState } from 'react';
import { api, messageOf, type AccountTrafficView, type TrafficCounters } from '../api';
import { TrafficEcg } from '../components/TrafficEcg';
import { TrendChart } from '../components/TrendChart';
import { useT } from '../i18n';
import type { Session } from '../session';
import { formatBytes, tzOffsetEast } from '../traffic';
import type { Transport } from '../transport';
import { LoopbackBadge, Shell } from '../Shell';

/** One period's card: the wire total of both hops over its in/out split. */
function SumCard({ title, counters }: { title: string; counters: TrafficCounters }) {
  const t = useT();
  return (
    <div className="card sumcard">
      <div className="cardbody">
        <p className="grouptitle">{title}</p>
        <p className="sumtotal" title={`${counters.total} B`}>{formatBytes(counters.total)}</p>
        <p className="muted sumdetail">
          {t('usage.in')} {formatBytes(counters.browserWireIn + counters.tunnelIn)} · {t('usage.out')} {formatBytes(counters.browserWireOut + counters.tunnelOut)}
        </p>
      </div>
    </div>
  );
}

export function UsagePage({ transport, session, onSignedOut }: { transport: Transport; session: Extract<Session, { state: 'signed-in' }>; onSignedOut: () => void }) {
  const whoami = session.whoami;
  const [view, setView] = useState<AccountTrafficView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [reload, setReload] = useState(0);
  const t = useT();

  useEffect(() => {
    let live = true;
    api
      .accountTraffic({ tzOffset: tzOffsetEast() })
      .then((answer) => {
        if (live) {
          setView(answer);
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

  // The slow auto-refresh of the cards: 30 s while visible, none while hidden (D7).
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

  const machines = (view?.rows ?? []).map((row) => ({ id: row.machineId, name: row.machineName }));
  return (
    <Shell
      page="usage"
      session={whoami}
      transport={transport}
      onSignedOut={onSignedOut}
      title={t('usage.title')}
      intro={<>{t('usage.intro')} <LoopbackBadge transport={transport} /></>}
      actions={
        <button type="button" className="secondary" onClick={() => setReload((count) => count + 1)}>
          {t('usage.refresh')}
        </button>
      }
    >
      {error !== null && <p className="error tint" role="alert">{error}</p>}
      {view === null && error === null && <p className="muted">{t('shell.loading')}</p>}
      {view !== null && view.rows.length === 0 && <p className="muted">{t('usage.empty')}</p>}
      {view !== null && (
        <section className="group" aria-labelledby="usage-cards">
          <h2 id="usage-cards" className="grouptitle">{t('usage.title')}</h2>
          <div className="sumcards">
            <SumCard title={t('usage.today')} counters={view.today} />
            <SumCard title={t('usage.month')} counters={view.month} />
            <SumCard title={t('usage.all_time')} counters={view.total} />
          </div>
        </section>
      )}
      <section className="group" aria-labelledby="usage-live">
        <h2 id="usage-live" className="grouptitle">{t('usage.live_rate')}</h2>
        <TrafficEcg machines={machines} />
      </section>
      {view !== null && (
        <section className="group" aria-labelledby="usage-trend">
          <h2 id="usage-trend" className="grouptitle">{t('usage.trend_24h')}</h2>
          <TrendChart points={view.trend.hourly} hourly label={t('usage.trend_24h')} />
        </section>
      )}
    </Shell>
  );
}
