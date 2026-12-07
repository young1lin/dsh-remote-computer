import { useEffect, useState } from 'react';
import { api, messageOf, type TrafficPeriod, type TrafficQueryParams } from '../api';
import { TrafficBreakdown } from '../components/TrafficBreakdown';
import { TrafficEcg } from '../components/TrafficEcg';
import { TrafficSummary } from '../components/TrafficSummary';
import { TrendChart } from '../components/TrendChart';
import { useT } from '../i18n';
import { HubLink, USAGE_PATH, type UsageScope } from '../navigation';
import type { SignedIn } from '../session';
import { LoopbackBadge, Shell } from '../Shell';
import { tzOffsetEast } from '../traffic';
import type { Transport } from '../transport';

const trafficRequests = {
  own: async (query: TrafficQueryParams) => ({ scope: 'own', view: await api.accountTraffic(query) }) as const,
  all: async (query: TrafficQueryParams) => ({ scope: 'all', view: await api.adminTraffic(query) }) as const,
};
type UsageData = Awaited<ReturnType<typeof trafficRequests[UsageScope]>>;

export function UsagePage({ scope, transport, session, onSignedOut }: {
  scope: UsageScope;
  transport: Transport;
  session: SignedIn;
  onSignedOut: () => void;
}) {
  const t = useT();
  const [refresh, setRefresh] = useState(0);
  const [period, setPeriod] = useState<TrafficPeriod>('today');
  const admin = session.whoami.admin;
  return (
    <Shell
      page="usage"
      session={session.whoami}
      transport={transport}
      onSignedOut={onSignedOut}
      title={t('shell.nav_usage')}
      intro={<>{t(scope === 'all' ? 'traffic.intro' : 'usage.intro')} <LoopbackBadge transport={transport} /></>}
      actions={
        <button type="button" className="secondary" onClick={() => setRefresh((count) => count + 1)}>
          {t('usage.refresh')}
        </button>
      }
    >
      {admin && (
        <nav className="usage-scope" aria-label={t('usage.scope')}>
          <HubLink href={USAGE_PATH.own} aria-current={scope === 'own' ? 'page' : undefined}>{t('usage.scope_own')}</HubLink>
          <HubLink href={USAGE_PATH.all} aria-current={scope === 'all' ? 'page' : undefined}>{t('usage.scope_all')}</HubLink>
        </nav>
      )}
      <UsageContent key={scope} scope={scope} refresh={refresh} period={period} onPeriodChange={setPeriod} />
    </Shell>
  );
}

function UsageContent({ scope, refresh, period, onPeriodChange }: {
  scope: UsageScope;
  refresh: number;
  period: TrafficPeriod;
  onPeriodChange: (period: TrafficPeriod) => void;
}) {
  const t = useT();
  const [data, setData] = useState<UsageData | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [poll, setPoll] = useState(0);

  useEffect(() => {
    let live = true;
    trafficRequests[scope]({ tzOffset: tzOffsetEast() })
      .then((answer) => {
        if (!live) return;
        setData(answer);
        setError(null);
      })
      .catch((caught: unknown) => {
        if (live) setError(caught);
      });
    return () => {
      live = false;
    };
  }, [scope, refresh, poll]);

  // The visible scope owns its pull timer. Re-entering a hidden tab refreshes immediately.
  useEffect(() => {
    let timer: number | undefined;
    function schedule() {
      window.clearInterval(timer);
      timer = document.hidden ? undefined : window.setInterval(() => setPoll((count) => count + 1), 30_000);
    }
    function onVisibility() {
      schedule();
      if (!document.hidden) setPoll((count) => count + 1);
    }
    schedule();
    document.addEventListener('visibilitychange', onVisibility);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', onVisibility);
    };
  }, []);

  const view = data?.view;
  const machines = data?.scope === 'own' ? data.view.rows.map((row) => ({ id: row.machineId, name: row.machineName })) : [];
  const hourly = period === 'today';
  return (
    <>
      {error !== null && <p className="error tint" role="alert">{messageOf(error, t)}</p>}
      {!view && error === null && <p className="muted">{t('shell.loading')}</p>}
      {view && view.rows.length === 0 && <p className="muted">{t('usage.empty')}</p>}
      {view && <TrafficSummary data={view} period={period} onPeriodChange={onPeriodChange} />}
      {scope === 'own' && (
        <section className="group" aria-labelledby="usage-live">
          <h2 id="usage-live" className="grouptitle">{t('usage.live_rate')}</h2>
          <TrafficEcg machines={machines} />
        </section>
      )}
      {view && <TrendChart key={hourly ? 'hourly' : 'daily'} points={hourly ? view.trend.hourly : view.trend.daily} hourly={hourly} tzOffset={view.tzOffset} />}
      {data?.scope === 'all' && data.view.rows.length > 0 && <TrafficBreakdown data={data.view} />}
    </>
  );
}
