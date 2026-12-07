// The traffic pull routes' client side (design docs/designs/hub-event-bus-2026-12-07.md section 6,
// T7/T9/T11): the query builder (period + tzOffset minutes EAST of UTC), the aggregation shapes
// the Hub answers (crates/hub/src/traffic_store.rs TrafficAggregation), the byte formatter and
// the trend gap fill. Pure logic; src/traffic.test.ts holds it.

import type { TrafficCounters } from './api.ts';

export type TrafficPeriod = 'today' | 'month' | 'all';

export interface TrafficQueryParams {
  period?: TrafficPeriod;
  /** Minutes east of UTC (the Hub validates the range); JS getTimezoneOffset() is negated. */
  tzOffset?: number;
}

/** The query of a traffic pull: only the values that are set, in a fixed order. */
export function trafficQuery(params: TrafficQueryParams): string {
  const query = new URLSearchParams();
  if (params.period) query.set('period', params.period);
  if (params.tzOffset !== undefined) query.set('tzOffset', String(params.tzOffset));
  const encoded = query.toString();
  return encoded === '' ? '' : '?' + encoded;
}

/** The reader's offset in minutes east of UTC (what the Hub asks for). */
export function tzOffsetEast(now: Date = new Date()): number {
  return -now.getTimezoneOffset();
}

/** One zero-filled trend point: the bucket start (epoch ms) and its sums (TrendPoint, flattened). */
export interface TrafficTrendPoint extends TrafficCounters {
  tsMs: number;
}

/** The 24 h hourly and 30 d daily trend, zero-filled by the Hub. */
export interface TrafficTrend {
  hourly: TrafficTrendPoint[];
  daily: TrafficTrendPoint[];
}

/** What a pull route answers beside its rows (TrafficAggregation, camelCase). */
export interface TrafficAggregation {
  period: TrafficPeriod;
  tzOffset: number;
  /** The sums of the selected period. */
  summary: TrafficCounters;
  today: TrafficCounters;
  month: TrafficCounters;
  /** The lifetime cumulative totals (beyond the 90-day bucket window). */
  total: TrafficCounters;
  trend: TrafficTrend;
}

/** GET /api/v0/account/traffic: the aggregation plus the account's own per-machine rows. */
export interface AccountTrafficView extends TrafficAggregation {
  rows: (TrafficCounters & { machineId: string; machineName: string })[];
}

export const HOUR_MS = 3_600_000;
export const DAY_MS = 86_400_000;

/** A zero point of one bucket start. */
export function zeroPoint(tsMs: number): TrafficTrendPoint {
  return { tsMs, browserWireIn: 0, browserWireOut: 0, browserOrigIn: 0, browserOrigOut: 0, tunnelIn: 0, tunnelOut: 0, total: 0 };
}

/** Fill the gaps of a trend client-side: every step from the first to the last bucket is present,
 *  a missing one as zero (the Hub already zero-fills; this keeps the chart whole regardless). */
export function fillTrendGaps(points: readonly TrafficTrendPoint[], stepMs: number): TrafficTrendPoint[] {
  if (points.length === 0 || stepMs <= 0) return points.slice();
  const sorted = [...points].sort((a, b) => a.tsMs - b.tsMs);
  const byTs = new Map<number, TrafficTrendPoint>();
  for (const point of sorted) byTs.set(point.tsMs, point);
  const out: TrafficTrendPoint[] = [];
  const end = sorted[sorted.length - 1].tsMs;
  for (let ts = sorted[0].tsMs; ts <= end; ts += stepMs) {
    out.push(byTs.get(ts) ?? zeroPoint(ts));
  }
  return out;
}

/** Bytes in human units (1024-based): the exact byte count stays in the cell's title. */
export function formatBytes(n: number): string {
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
