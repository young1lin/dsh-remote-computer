import assert from 'node:assert/strict';
import test from 'node:test';
import { RING_CAPACITY, appendPoint, formatRate, niceMax, seriesMax, traceIndex, traceXY, type EcgPoint } from './ecg.ts';

const point = (ts: number, wireIn: number, wireOut = 0, tunnelIn = 0, tunnelOut = 0): EcgPoint => ({ ts, wireIn, wireOut, tunnelIn, tunnelOut });

test('the ring appends in order, replaces an equal ts, and drops an older one', () => {
  let ring = appendPoint([], point(1000, 5));
  ring = appendPoint(ring, point(2000, 7));
  assert.deepEqual(ring.map((p) => p.ts), [1000, 2000]);
  ring = appendPoint(ring, point(2000, 9));
  assert.deepEqual(ring.map((p) => [p.ts, p.wireIn]), [[1000, 5], [2000, 9]], 'latest wins per ts');
  ring = appendPoint(ring, point(1500, 100));
  assert.equal(ring.length, 2, 'an older sample is dropped');
  assert.equal(ring[1].wireIn, 9);
});

test('a gap fills flat at the previous rates; the capacity bounds the ring', () => {
  let ring = appendPoint([], point(1000, 10, 20, 30, 40));
  ring = appendPoint(ring, point(6000, 50, 60, 70, 80));
  assert.deepEqual(ring.map((p) => p.ts), [1000, 2000, 3000, 4000, 5000, 6000]);
  assert.deepEqual(ring[3], { ...point(4000, 10, 20, 30, 40), estimated: true }, 'an inspected gap stays flat and is marked as held');
  assert.deepEqual(ring[5], point(6000, 50, 60, 70, 80));
  // A huge gap cannot grow the ring past its capacity.
  ring = appendPoint(ring, point(1000000, 1));
  assert.ok(ring.length <= RING_CAPACITY);
  // The window slides: the oldest points fall off.
  let full: EcgPoint[] = [];
  for (let i = 0; i < RING_CAPACITY + 10; i += 1) full = appendPoint(full, point(i * 1000, i));
  assert.equal(full.length, RING_CAPACITY);
  assert.equal(full[full.length - 1].wireIn, RING_CAPACITY + 9);
  assert.equal(full[0].wireIn, 10);
});

test('the Y axis picks a 1/2/5 maximum with a 1 KB/s floor', () => {
  assert.equal(niceMax(0), 1024);
  assert.equal(niceMax(500), 1024);
  assert.equal(niceMax(1024), 1024);
  assert.equal(niceMax(1500), 2000);
  assert.equal(niceMax(3000), 5000);
  assert.equal(niceMax(100000), 100000);
  assert.equal(niceMax(102400), 200000);
  assert.equal(niceMax(1048576), 2000000);
  assert.equal(niceMax(Number.NaN), 1024);
});

test('the series max sees the wire always and the tunnel only with the overlay', () => {
  const ring = [point(1000, 5, 6, 100, 200)];
  assert.equal(seriesMax(ring, false), 6);
  assert.equal(seriesMax(ring, true), 200);
  assert.equal(seriesMax([], true), 0);
});

test('rates read in B/s, KB/s and MB/s', () => {
  assert.equal(formatRate(0), '0 B/s');
  assert.equal(formatRate(999), '999 B/s');
  assert.equal(formatRate(1024), '1.0 KB/s');
  assert.equal(formatRate(1536), '1.5 KB/s');
  assert.equal(formatRate(1048576), '1.0 MB/s');
  assert.equal(formatRate(104857600), '100 MB/s');
});

test('the trace scrolls left: newest at the right edge, y flipped and clamped', () => {
  const ring = [point(1000, 0), point(2000, 50), point(3000, 100)];
  const xy = traceXY(ring, (p) => p.wireIn, 179, 100, 100, 180);
  assert.deepEqual(xy[2], [179, 0], 'the newest, at the max, sits top-right');
  assert.deepEqual(xy[1], [178, 50]);
  assert.deepEqual(xy[0], [177, 100], 'zero sits on the baseline');
  for (const [index, [x]] of xy.entries()) assert.equal(traceIndex(ring.length, x / 179), index);
  assert.ok(traceIndex(ring.length, 0.5) < 0, 'the unused part of a short series has no sample');
  const clamped = traceXY([point(1000, 500)], (p) => p.wireIn, 100, 100, 100, 180);
  assert.deepEqual(clamped[0], [100, 0], 'above the axis clamps to the top');
  assert.deepEqual(traceXY([], (p) => p.wireIn, 100, 100, 100), []);
});
