import type { TrafficCounters, TrafficView } from '../api';
import { useT } from '../i18n';
import { formatBytes } from '../traffic';

const columns = [
  ['browserWireIn', 'traffic.browser_in'],
  ['browserWireOut', 'traffic.browser_out'],
  ['browserOrigIn', 'traffic.orig_in'],
  ['browserOrigOut', 'traffic.orig_out'],
  ['tunnelIn', 'traffic.tunnel_in'],
  ['tunnelOut', 'traffic.tunnel_out'],
  ['total', 'traffic.total'],
] as const;

/** The six counters and the wire total of one row, in the table's fixed column order. */
function CounterCells({ c }: { c: TrafficCounters }) {
  const t = useT();
  return columns.map(([key, label]) => (
    <td key={key} role="cell" className={key === 'total' ? 'total' : undefined} title={`${c[key]} B`}>
      <span className="mobile-counter-label" aria-hidden="true">{t(label)}</span>
      {formatBytes(c[key])}
    </td>
  ));
}

function CounterHead() {
  const t = useT();
  return columns.map(([key, label]) => <th key={key} scope="col" role="columnheader">{t(label)}</th>);
}

export function TrafficBreakdown({ data }: { data: TrafficView }) {
  const t = useT();
  return (
    <section className="group" aria-labelledby="traffic-breakdown">
      <h2 id="traffic-breakdown" className="grouptitle">{t('traffic.lifetime_breakdown')}</h2>
      <p className="muted">{t('traffic.hint')}</p>
      <div className="group">
        <h3 className="grouptitle">{t('traffic.by_account')}</h3>
        <div className="tablewrap">
          <table className="traffic" role="table">
            <thead role="rowgroup"><tr role="row"><th className="name" scope="col" role="columnheader">{t('traffic.account')}</th><CounterHead /></tr></thead>
            <tbody role="rowgroup">
              {data.byAccount.map((row) => (
                <tr role="row" key={row.accountId}><td role="cell" className="name">{row.accountName}</td><CounterCells c={row} /></tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>
      <div className="group">
        <h3 className="grouptitle">{t('traffic.by_machine')}</h3>
        <div className="tablewrap">
          <table className="traffic" role="table">
            <thead role="rowgroup"><tr role="row"><th className="name" scope="col" role="columnheader">{t('traffic.machine')}</th><CounterHead /></tr></thead>
            <tbody role="rowgroup">
              {data.byMachine.map((row) => (
                <tr role="row" key={row.machineId}><td role="cell" className="name">{row.machineName}</td><CounterCells c={row} /></tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>
      <div className="group">
        <h3 className="grouptitle">{t('traffic.detail')}</h3>
        <div className="tablewrap">
          <table className="traffic" role="table">
            <thead role="rowgroup"><tr role="row"><th className="name" scope="col" role="columnheader">{t('traffic.account')}</th><th className="name" scope="col" role="columnheader">{t('traffic.machine')}</th><CounterHead /></tr></thead>
            <tbody role="rowgroup">
              {data.rows.map((row) => (
                <tr role="row" key={`${row.accountId}/${row.machineId}`}>
                  <td role="cell" className="name">{row.accountName}</td>
                  <td role="cell" className="name" title={row.machineId}>{row.machineName}</td>
                  <CounterCells c={row} />
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>
    </section>
  );
}
