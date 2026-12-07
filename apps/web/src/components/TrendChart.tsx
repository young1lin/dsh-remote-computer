// The trend chart of a traffic pull (design section 6/7): one SVG bar per zero-filled bucket,
// the browser wire in (green) under the out (amber). SVG drawing attributes only - no inline
// style (the Hub's CSP is 'self'); the fills come from the CSS tokens through the classes of
// styles.css. The same chart serves the member's 24 h and the admin's 24 h/30 d windows.
import { useLocale, useT } from '../i18n';
import { DAY_MS, HOUR_MS, fillTrendGaps, formatBytes, type TrafficTrendPoint } from '../traffic';

const WIDTH = 600;
const HEIGHT = 120;

export function TrendChart({ points, hourly, label }: { points: TrafficTrendPoint[]; hourly: boolean; label: string }) {
  const t = useT();
  const locale = useLocale();
  const filled = fillTrendGaps(points, hourly ? HOUR_MS : DAY_MS);
  if (filled.length === 0) return <p className="muted">{t('usage.trend_empty')}</p>;
  const tag = locale === 'zh' ? 'zh-CN' : 'en-US';
  const bucketTime = new Intl.DateTimeFormat(tag, hourly ? { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' } : { month: 'short', day: 'numeric' });
  const axisTime = new Intl.DateTimeFormat(tag, hourly ? { hour: '2-digit', minute: '2-digit' } : { month: 'short', day: 'numeric' });
  let max = 1;
  for (const point of filled) max = Math.max(max, point.browserWireIn + point.browserWireOut);
  const barWidth = WIDTH / filled.length;
  return (
    <div className="trend">
      <h3 className="grouptitle">{label}</h3>
      <svg className="trendchart" viewBox={`0 0 ${WIDTH} ${HEIGHT}`} preserveAspectRatio="none" role="img" aria-label={label}>
        {filled.map((point, i) => {
          const inHeight = (point.browserWireIn / max) * HEIGHT;
          const outHeight = (point.browserWireOut / max) * HEIGHT;
          const x = i * barWidth;
          const width = Math.max(1, barWidth - 2);
          const title = `${bucketTime.format(point.tsMs)} · ${t('usage.in')} ${formatBytes(point.browserWireIn)} · ${t('usage.out')} ${formatBytes(point.browserWireOut)}`;
          return (
            <g key={point.tsMs}>
              <title>{title}</title>
              <rect className="trendbar-in" x={x} y={HEIGHT - inHeight} width={width} height={inHeight} />
              <rect className="trendbar-out" x={x} y={HEIGHT - inHeight - outHeight} width={width} height={outHeight} />
            </g>
          );
        })}
      </svg>
      <div className="trendaxis" aria-hidden="true">
        <span>{axisTime.format(filled[0].tsMs)}</span>
        <span>{axisTime.format(filled[filled.length - 1].tsMs)}</span>
      </div>
    </div>
  );
}
