// One period's traffic card (the usage page and the admin monitor): the wire total of both hops
// over its in/out split. The exact byte count stays in the figure's title.
import type { TrafficCounters } from '../api';
import { useT } from '../i18n';
import { formatBytes } from '../traffic';

export function SumCard({ title, counters, selected = false }: { title: string; counters: TrafficCounters; selected?: boolean }) {
  const t = useT();
  return (
    <div className={'card sumcard' + (selected ? ' selected' : '')}>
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
