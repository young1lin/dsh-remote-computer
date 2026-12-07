import assert from 'node:assert/strict';
import test from 'node:test';
import { DAY_MS, HOUR_MS, fillTrendGaps, formatBytes, trafficQuery, tzOffsetEast, zeroPoint } from './traffic.ts';

test('the query carries period and tzOffset only when set', () => {
  assert.equal(trafficQuery({}), '');
  assert.equal(trafficQuery({ period: 'today' }), '?period=today');
  assert.equal(trafficQuery({ period: 'month', tzOffset: -480 }), '?period=month&tzOffset=-480');
  assert.equal(trafficQuery({ tzOffset: 0 }), '?tzOffset=0');
  assert.equal(trafficQuery({ tzOffset: 330 }), '?tzOffset=330');
});

test('the offset is minutes east of UTC: getTimezoneOffset negated', () => {
  // A zone UTC+8 answers -480 from getTimezoneOffset; the Hub wants +480.
  const fake = { getTimezoneOffset: () => -480 } as Date;
  assert.equal(tzOffsetEast(fake), 480);
  const fakeWest = { getTimezoneOffset: () => 300 } as Date;
  assert.equal(tzOffsetEast(fakeWest), -300);
});

test('the trend gap fill keeps every step from the first to the last bucket', () => {
  const a = { ...zeroPoint(0), total: 5, browserWireIn: 5 };
  const c = { ...zeroPoint(2 * HOUR_MS), total: 7, browserWireOut: 7 };
  const filled = fillTrendGaps([c, a], HOUR_MS);
  assert.deepEqual(filled.map((p) => p.tsMs), [0, HOUR_MS, 2 * HOUR_MS]);
  assert.deepEqual(filled[1], zeroPoint(HOUR_MS), 'the missing hour is zero');
  assert.equal(filled[0].total, 5);
  assert.equal(filled[2].total, 7);
  assert.deepEqual(fillTrendGaps([], HOUR_MS), []);
  assert.deepEqual(fillTrendGaps([a], DAY_MS), [a], 'one point stays one');
});

test('bytes read in 1024-based units', () => {
  assert.equal(formatBytes(0), '0 B');
  assert.equal(formatBytes(1023), '1023 B');
  assert.equal(formatBytes(1024), '1.0 KB');
  assert.equal(formatBytes(1536), '1.5 KB');
  assert.equal(formatBytes(1048576), '1.0 MB');
  assert.equal(formatBytes(1073741824), '1.0 GB');
  assert.equal(formatBytes(1099511627776), '1.0 TB');
});
