// leave() at the tunnel client level: the fallback when the Hub does not close the tunnel after
// machine-leave. The gate-level cases (the Hub closes 1008 machine_left, leave without a
// tunnel) are in gate.test.ts; here the wait is shortened through the client's own option.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const { bundle } = await import('./helpers/bundle.ts')
const { TunnelClient } = await bundle('../src/tunnel.ts')
const { FakeHub } = await bundle('helpers/fake-hub.ts')
const { createHelloSigner, loadOrCreateDeviceKey } = await bundle('helpers/entry-hello.ts')

test('leave() waits at most leaveTimeoutMs for the Hub, then closes the tunnel itself: stopped', async () => {
  const hub = new FakeHub({ answerLeave: false })
  await hub.start()
  const dir = mkdtempSync(join(tmpdir(), 'drc-gate-'))
  try {
    const device = loadOrCreateDeviceKey(dir)
    let announcedReady: () => void = () => {}
    const ready = new Promise<void>((resolve) => {
      announcedReady = resolve
    })
    const client = new TunnelClient({
      hubUrl: hub.url,
      device: { deviceId: device.deviceId, name: 'office pc' },
      helloSigner: createHelloSigner(device.signSk),
      pluginVersion: 'test',
      capabilities: {},
      join: 'ticket-1',
      // No stream is opened in this test, so the loopback client is never called.
      upstream: {},
      leaveTimeoutMs: 150,
      onReady: () => announcedReady(),
    })
    await ready
    const leftAt = Date.now()
    await client.leave()
    const took = Date.now() - leftAt
    assert.deepEqual(hub.leaves, ['{"t":"machine-leave"}'])
    assert.ok(took >= 140, 'the wait was the shortened one: ' + took + ' ms')
    assert.ok(took < 3000, 'not the 5 s default: ' + took + ' ms')
    assert.deepEqual(hub.clientCloses.map((c: { code: number; reason: string }) => [c.code, c.reason]), [[1000, 'the gate stopped']], 'the gate closed the tunnel itself')
    assert.deepEqual(await client.done, { kind: 'stopped' })
    assert.equal(hub.connections, 1, 'no reconnect')
  } finally {
    rmSync(dir, { recursive: true, force: true })
    await hub.stop()
  }
})
