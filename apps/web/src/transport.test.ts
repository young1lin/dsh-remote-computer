import assert from 'node:assert/strict';
import test from 'node:test';
import { classifyTransport, formatRetry, isLocalhost } from './transport.ts';

test('https is tls, http on localhost is the dev loopback, http elsewhere is refused', () => {
  assert.deepEqual(classifyTransport({ protocol: 'https:', hostname: 'hub.example.com' }), { kind: 'tls' });
  for (const hostname of ['localhost', '127.0.0.1', '[::1]', 'dev.localhost']) {
    assert.deepEqual(classifyTransport({ protocol: 'http:', hostname }), { kind: 'dev-loopback' }, hostname);
  }
  const refused = classifyTransport({ protocol: 'http:', hostname: '192.168.1.20' });
  assert.equal(refused.kind, 'refused');
  assert.match((refused as { reason: string }).reason, /plain http/);
  assert.equal(classifyTransport({ protocol: 'file:', hostname: '' }).kind, 'refused');
  assert.ok(isLocalhost('localhost') && !isLocalhost('localhost.evil.example'));
});

test('retry delays are written in whole units', () => {
  assert.equal(formatRetry(900_000), '15 minutes');
  assert.equal(formatRetry(3_600_000), '1 hour');
  assert.equal(formatRetry(7_200_000), '2 hours');
  assert.equal(formatRetry(86_400_000), '24 hours');
  assert.equal(formatRetry(45_000), '45 seconds');
  assert.equal(formatRetry(1), '1 second');
});
