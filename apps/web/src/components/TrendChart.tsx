import { useState, type KeyboardEvent } from 'react';
import { intlTag, useLocale, useT } from '../i18n';
import { DAY_MS, HOUR_MS, fillTrendGaps, formatBytes, type TrafficTrendPoint } from '../traffic';

const WIDTH = 600;
const HEIGHT = 120;

export function chartKey(event: KeyboardEvent, index: number, count: number): number | null {
  let next: number;
  switch (event.key) {
    case 'Home': next = 0; break;
    case 'End': next = count - 1; break;
    case 'ArrowLeft': next = index - 1; break;
    case 'ArrowRight': next = index + 1; break;
    default: return null;
  }
  event.preventDefault();
  return Math.max(0, Math.min(count - 1, next));
}

export function pointerFraction(element: Element, clientX: number): number {
  const { left, width } = element.getBoundingClientRect();
  return Math.max(0, Math.min(1, (clientX - left) / Math.max(1, width)));
}

export function TrendChart({ points, hourly, tzOffset }: { points: TrafficTrendPoint[]; hourly: boolean; tzOffset: number }) {
  const t = useT();
  const locale = useLocale();
  const [selectedTime, setSelectedTime] = useState<number | null>(null);
  const filled = fillTrendGaps(points, hourly ? HOUR_MS : DAY_MS);
  const selected = filled.findIndex((point) => point.tsMs === selectedTime);
  const current = filled[selected < 0 ? filled.length - 1 : selected];
  const label = t(hourly ? 'usage.trend_24h' : 'traffic.trend_daily');
  const tag = intlTag(locale);
  const bucketTime = new Intl.DateTimeFormat(tag, hourly ? { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' } : { month: 'short', day: 'numeric', timeZone: 'UTC' });
  const axisTime = new Intl.DateTimeFormat(tag, hourly ? { hour: '2-digit', minute: '2-digit' } : { month: 'short', day: 'numeric', timeZone: 'UTC' });
  // A daily bucket starts at midnight in the offset sent to the Hub.
  const displayTime = (ts: number) => hourly ? ts : ts + tzOffset * 60_000;
  const max = Math.max(1, ...filled.map((point) => point.browserWireIn + point.browserWireOut));
  const barWidth = WIDTH / Math.max(1, filled.length);

  function inspect(element: Element, clientX: number) {
    const i = Math.min(filled.length - 1, Math.floor(pointerFraction(element, clientX) * filled.length));
    setSelectedTime(filled[i]?.tsMs ?? null);
  }

  return (
    <section className="group" aria-labelledby="traffic-trend">
      <h2 id="traffic-trend" className="grouptitle">{label}</h2>
      {current === undefined ? <p className="muted">{t('usage.trend_empty')}</p> : (
        <div className="card">
          <div className="cardbody">
            <div
              className="chart-plot"
              tabIndex={0}
              role="group"
              aria-label={label}
              aria-describedby="trend-points-help"
              onPointerMove={(event) => {
                if (event.pointerType === 'mouse') inspect(event.currentTarget, event.clientX);
              }}
              onPointerUp={(event) => inspect(event.currentTarget, event.clientX)}
              onPointerLeave={(event) => {
                if (event.pointerType === 'mouse') setSelectedTime(null);
              }}
              onKeyDown={(event) => {
                const i = chartKey(event, selected < 0 ? filled.length - 1 : selected, filled.length);
                if (i !== null) setSelectedTime(filled[i].tsMs);
                if (event.key === 'Escape') setSelectedTime(null);
              }}
            >
              <svg className="trendchart" viewBox={`0 0 ${WIDTH} ${HEIGHT}`} preserveAspectRatio="none" aria-hidden="true">
                {filled.map((point, i) => {
                  const inHeight = (point.browserWireIn / max) * HEIGHT;
                  const outHeight = (point.browserWireOut / max) * HEIGHT;
                  const x = i * barWidth;
                  const width = Math.max(1, barWidth - 2);
                  return (
                    <g key={point.tsMs}>
                      {i === selected && <rect className="trend-cursor" x={x} y="0" width={barWidth} height={HEIGHT} />}
                      <rect className="trendbar-in" x={x} y={HEIGHT - inHeight} width={width} height={inHeight} />
                      <rect className="trendbar-out" x={x} y={HEIGHT - inHeight - outHeight} width={width} height={outHeight} />
                    </g>
                  );
                })}
              </svg>
            </div>
            <div className="trendaxis" aria-hidden="true">
              <span>{axisTime.format(displayTime(filled[0].tsMs))}</span>
              <span>{axisTime.format(displayTime(filled[filled.length - 1].tsMs))}</span>
            </div>
            <div className="chart-reading">
              <time dateTime={new Date(current.tsMs).toISOString()}>{bucketTime.format(displayTime(current.tsMs))}</time>
              <span className="chart-in">{t('usage.in')} <strong>{formatBytes(current.browserWireIn)}</strong></span>
              <span className="chart-out">{t('usage.out')} <strong>{formatBytes(current.browserWireOut)}</strong></span>
              <span>{t('traffic.total')} <strong>{formatBytes(current.browserWireIn + current.browserWireOut)}</strong></span>
            </div>
            <p id="trend-points-help" className="muted chart-hint">{t('usage.trend_hint')} {t('usage.inspect_hint')}</p>
          </div>
        </div>
      )}
    </section>
  );
}
