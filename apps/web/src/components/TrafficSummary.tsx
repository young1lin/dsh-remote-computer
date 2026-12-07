import { useT } from '../i18n';
import { formatBytes, type TrafficAggregation, type TrafficPeriod } from '../traffic';

const periods = ['today', 'month', 'all'] as const;

export function TrafficSummary({ data, period, onPeriodChange }: {
  data: TrafficAggregation;
  period: TrafficPeriod;
  onPeriodChange: (period: TrafficPeriod) => void;
}) {
  const t = useT();
  const names = { today: t('usage.today'), month: t('usage.month'), all: t('usage.all_time') };
  const counters = { today: data.today, month: data.month, all: data.total };
  const selected = counters[period];
  return (
    <section className="group" aria-labelledby="traffic-summary">
      <h2 id="traffic-summary" className="grouptitle">{t('usage.summary')}</h2>
      <div className="sumcards" role="group" aria-label={t('traffic.period_label')}>
        {periods.map((id) => (
          <button
            type="button"
            key={id}
            className="sumcard"
            aria-pressed={id === period}
            aria-controls="traffic-period-detail"
            onClick={() => onPeriodChange(id)}
          >
            <span>{names[id]}</span>
            <strong className="sumtotal">{formatBytes(counters[id].total)}</strong>
          </button>
        ))}
      </div>
      <div id="traffic-period-detail" className="card">
        <div className="cardbody">
          <h3 className="grouptitle">{t('usage.period_detail', { period: names[period] })}</h3>
          <dl className="traffic-detail">
            <div><dt>{t('traffic.browser_in')}</dt><dd>{formatBytes(selected.browserWireIn)}</dd></div>
            <div><dt>{t('traffic.browser_out')}</dt><dd>{formatBytes(selected.browserWireOut)}</dd></div>
            <div><dt>{t('traffic.tunnel_in')}</dt><dd>{formatBytes(selected.tunnelIn)}</dd></div>
            <div><dt>{t('traffic.tunnel_out')}</dt><dd>{formatBytes(selected.tunnelOut)}</dd></div>
          </dl>
        </div>
      </div>
    </section>
  );
}
