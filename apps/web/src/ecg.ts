// The live ECG's pure math (design docs/designs/hub-event-bus-2026-12-07.md section 7, T9):
// the sample ring with flat gap-fill, the auto-scaled Y axis and the trace geometry. The canvas
// component (src/components/TrafficEcg.tsx) draws what these functions decide; src/ecg.test.ts
// holds them. No DOM here.

/** One point of a trace: the four rates (B/s) at a sample time. */
export interface EcgPoint {
  ts: number;
  wireIn: number;
  wireOut: number;
  tunnelIn: number;
  tunnelOut: number;
  estimated?: true;
}

/** The ring the Hub keeps (~3 min at 1 Hz); the client holds the same window per series. */
export const RING_CAPACITY = 180;
/** The sampler's tick: gaps between samples are filled flat at this step (zero-tick semantics). */
export const SAMPLE_STEP_MS = 1000;

/** Append a sample to a series ring: latest-wins per ts (an equal ts replaces, an older one is
 *  dropped), a newer one fills the gap flat at the previous rates (the server publishes on a
 *  nonzero delta plus a ~5 s heartbeat, so an idle trace stays flat instead of dropping). */
export function appendPoint(ring: readonly EcgPoint[], point: EcgPoint, capacity: number = RING_CAPACITY): EcgPoint[] {
  const last = ring.length > 0 ? ring[ring.length - 1] : null;
  if (last !== null && point.ts < last.ts) return ring.slice();
  if (last !== null && point.ts === last.ts) return [...ring.slice(0, -1), point];
  const next = ring.slice();
  if (last !== null) {
    const gap = Math.floor((point.ts - last.ts) / SAMPLE_STEP_MS);
    const fill = Math.min(Math.max(0, gap - 1), capacity);
    for (let i = 1; i <= fill; i += 1) {
      next.push({ ...last, ts: last.ts + i * SAMPLE_STEP_MS, estimated: true });
    }
  }
  next.push(point);
  return next.length > capacity ? next.slice(next.length - capacity) : next;
}

/** The largest value a series shows: the wire rates always, the tunnel rates with the overlay. */
export function seriesMax(ring: readonly EcgPoint[], overlay: boolean): number {
  let max = 0;
  for (const point of ring) {
    max = Math.max(max, point.wireIn, point.wireOut);
    if (overlay) max = Math.max(max, point.tunnelIn, point.tunnelOut);
  }
  return max;
}

/** The Y axis maximum: the smallest 1/2/5 x 10^k at or above the value, with a 1 KB/s floor so
 *  an idle chart keeps a sane axis instead of collapsing to zero. */
export function niceMax(value: number): number {
  const floor = 1024;
  if (!Number.isFinite(value) || value <= floor) return floor;
  const base = 10 ** Math.floor(Math.log10(value));
  for (const factor of [1, 2, 5, 10]) {
    if (factor * base >= value) return factor * base;
  }
  return 10 * base;
}

/** A rate in human units (1024-based): B/s, KB/s, MB/s, GB/s. */
export function formatRate(bytesPerSec: number): string {
  if (bytesPerSec < 1024) return `${Math.round(bytesPerSec)} B/s`;
  const units = ['KB/s', 'MB/s', 'GB/s'];
  let value = bytesPerSec;
  let unit = -1;
  do {
    value /= 1024;
    unit += 1;
  } while (value >= 1024 && unit < units.length - 1);
  return `${value >= 100 ? value.toFixed(0) : value.toFixed(1)} ${units[unit]}`;
}

/** The trace geometry: newest at the right edge, one step per point across the full window,
 *  y flipped (0 at the top). Values above the axis max clamp to the top edge. */
export function traceXY(
  ring: readonly EcgPoint[],
  pick: (point: EcgPoint) => number,
  width: number,
  height: number,
  yMax: number,
  capacity: number = RING_CAPACITY,
): [number, number][] {
  const n = ring.length;
  return ring.map((point, i) => {
    const x = width - ((n - 1 - i) / Math.max(1, capacity - 1)) * width;
    const y = height - (Math.min(pick(point), yMax) / yMax) * height;
    return [x, y];
  });
}

/** Map a position in the chart back to its nearest drawn sample. */
export function traceIndex(count: number, fraction: number): number {
  return count - 1 - Math.round((1 - fraction) * (RING_CAPACITY - 1));
}
