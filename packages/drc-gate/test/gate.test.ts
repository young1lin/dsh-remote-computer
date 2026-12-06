// The gate end to end: the real startGate, tunnel client, stream handlers and loopback client
// against an in-process fake Hub (the server side of page-tunnel/0, verifying the hello's
// signature) and an in-process fake DSH (cookie mint, stale answers, echo, big, slow and broken
// bodies, an echoing WebSocket). The fake Hub follows the contract: a bodyless request is an
// open closed by end at once.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { bundle } from './helpers/bundle.ts'

const api = await bundle('../src/index.ts')
const { FakeHub, DEFAULT_GRANT_EXPIRES_AT_MS } = await bundle('helpers/fake-hub.ts')
const { FakeDsh } = await bundle('helpers/fake-dsh.ts')
const { acceptKey } = await bundle('../src/ws/rfc6455.ts')

const sleep = (ms: number): Promise<void> => new Promise((resolve) => setTimeout(resolve, ms))
const MIB = 1 << 20
const BROWSER_KEY = 'dGhlIHNhbXBsZSBub25jZQ=='

class Events {
  readonly states: { s: string; detail: string | undefined; at: number }[] = []
  readonly joinEvents: { machineId: string; name: string; matchCode: string }[] = []
  readonly confirmEvents: { grantExpiresAtMs: number | null }[] = []
  readonly revokedAccess: { account: string; name: string }[] = []
  readonly logs: string[] = []
  state(s: string, detail?: string): void {
    this.states.push({ s, detail, at: Date.now() })
  }
  joined(info: { machineId: string; name: string; matchCode: string }): void {
    this.joinEvents.push(info)
  }
  confirmed(info: { grantExpiresAtMs: number | null }): void {
    this.confirmEvents.push(info)
  }
  accessRevoked(info: { account: string; name: string }): void {
    this.revokedAccess.push(info)
  }
  async waitForRevokedAccess(count: number, timeoutMs = 4000): Promise<void> {
    const until = Date.now() + timeoutMs
    while (this.revokedAccess.length < count) {
      if (Date.now() > until) throw new Error('timed out waiting for access-revoked (saw ' + JSON.stringify(this.revokedAccess) + ')')
      await sleep(10)
    }
  }
  log(line: string): void {
    this.logs.push(line)
  }
  async waitForConfirm(count: number, timeoutMs = 4000): Promise<void> {
    const until = Date.now() + timeoutMs
    while (this.confirmEvents.length < count) {
      if (Date.now() > until) throw new Error('timed out waiting for confirmed (saw ' + JSON.stringify(this.confirmEvents) + ')')
      await sleep(10)
    }
  }
  count(s: string): number {
    return this.states.filter((x) => x.s === s).length
  }
  first(s: string): { s: string; detail: string | undefined; at: number } | undefined {
    return this.states.find((x) => x.s === s)
  }
  get current(): string | undefined {
    return this.states[this.states.length - 1]?.s
  }
  async waitFor(s: string, minCount = 1, timeoutMs = 5000): Promise<void> {
    const until = Date.now() + timeoutMs
    while (this.count(s) < minCount) {
      if (Date.now() > until) throw new Error('timed out waiting for state ' + s + ' (saw ' + JSON.stringify(this.states.map((x) => x.s + (x.detail ? ':' + x.detail : ''))) + ')')
      await sleep(10)
    }
  }
}

interface Scenario {
  gate: { state: string; stop(): Promise<void>; leave(): Promise<void>; revokeAccess(account: string): string }
  events: Events
  hub: any
  dsh: any
  dir: string
  loopback: any
}

interface ScenarioOptions {
  hub?: Record<string, unknown>
  dsh?: Record<string, unknown>
  auth?: 'token' | 'header'
  /** How the gate learns the Hub: the add-machine link, the bare ticket with hubWs, or the url (default). */
  hubInput?: 'link' | 'ticket'
  join?: string
  name?: string
  /** Expected state after start; 'joined' by default. */
  startState?: string
  startTimeoutMs?: number
}

const addLink = (hub: any, ticket: string): string => hub.origin + '/add#ticket=' + ticket + '&hub=hubkey-1'
const newDir = (): string => mkdtempSync(join(tmpdir(), 'drc-gate-'))

function gateOptions(hub: any, dsh: any, dir: string, options: ScenarioOptions, events: Events, loopback: any): Record<string, unknown> {
  const opts: Record<string, unknown> = { deviceKeyDir: dir, name: options.name ?? 'office pc', upstream: dsh.origin, loopback, log: (line: string) => events.log(line) }
  if (options.hubInput === 'link') opts.hub = addLink(hub, options.join ?? 'ticket-1')
  else if (options.hubInput === 'ticket') {
    opts.hub = options.join
    opts.hubWs = hub.url
  } else {
    opts.hub = hub.url
    if (options.join !== undefined) opts.join = options.join
  }
  return opts
}

async function scenario(options: ScenarioOptions, run: (s: Scenario) => Promise<void>): Promise<void> {
  const hub = new FakeHub(options.hub ?? {})
  await hub.start()
  const dsh = new FakeDsh()
  Object.assign(dsh, options.dsh ?? {})
  await dsh.start()
  const dir = newDir()
  const events = new Events()
  const loopback = options.auth === 'header' ? api.loopbackAuth.header('x-dsh-auth', 'private-header-value-1') : api.loopbackAuth.token({ token: async () => dsh.token }, dsh.origin)
  const gate = api.startGate(gateOptions(hub, dsh, dir, options, events, loopback), events)
  try {
    if (options.startState !== 'none') await events.waitFor(options.startState ?? 'joined', 1, options.startTimeoutMs ?? 5000)
    await run({ gate, events, hub, dsh, dir, loopback })
  } finally {
    await gate.stop()
    await dsh.stop()
    await hub.stop()
    rmSync(dir, { recursive: true, force: true })
  }
}

const browserHeaders = (extra: [string, string][] = []): [string, string][] => [['host', 'office-pc.local'], ['origin', 'http://office-pc.local'], ['referer', 'http://office-pc.local/page'], ['cookie', 'browser=1'], ['connection', 'keep-alive'], ['accept', '*/*'], ...extra]
const open = (stream: number, method: string, path: string, extra: [string, string][] = []) => ({ type: 'open', stream, request: { method, path, headers: browserHeaders(extra) } })
const data = (stream: number, payload: Uint8Array | string, text = false) => ({ type: 'data', stream, text, payload: typeof payload === 'string' ? new TextEncoder().encode(payload) : payload })
const utf8 = (value: string): Uint8Array => new TextEncoder().encode(value)
/** A bodyless request as the Hub sends it: the open, then end at once. */
const get = (hub: any, stream: number, path: string, extra?: [string, string][]): void => {
  hub.send(open(stream, 'GET', path, extra))
  hub.send({ type: 'end', stream })
}
const upgradeOpen = (stream: number, extra: [string, string][] = []) => open(stream, 'GET', '/api/remote.mux', [['upgrade', 'websocket'], ['sec-websocket-key', BROWSER_KEY], ['sec-websocket-version', '13'], ...extra])
const dataBytes = (hub: any, stream: number): number => hub.of('data', stream).reduce((n: number, f: any) => n + f.payload.byteLength, 0)
const text = (bytes: Uint8Array): string => new TextDecoder().decode(bytes)

async function expectSilence(hub: any, ms = 150): Promise<void> {
  const before = hub.frames.length
  await sleep(ms)
  assert.equal(hub.frames.length, before, 'no more frames: ' + JSON.stringify(hub.frames.slice(before).map((f: any) => f.type)))
}

function assertNoSecrets(lines: string[], ...secrets: string[]): void {
  for (const line of lines) for (const secret of secrets) assert.ok(!line.includes(secret), 'a secret reached a log line (' + secret + '): ' + line)
}

test('join by link: hello shape, signature, machine, tunnel-ready, joined, pin and machine.json', async () => {
  await scenario({ hubInput: 'link', join: 'ticket-abc_1', name: 'office pc' }, async ({ events, hub, dir }) => {
    assert.equal(hub.hellos.length, 1)
    assert.equal(hub.hellos[0].verdict, 'ok', 'the hello signature verifies like the Hub does')
    const hello = hub.hellos[0].hello
    const identity = JSON.parse(readFileSync(join(dir, 'identity.json'), 'utf8')) as { deviceId: string }
    assert.equal(hello.t, 'hello')
    assert.equal(hello.role, 'host')
    assert.equal(hello.deviceId, identity.deviceId)
    assert.equal(hello.name, 'office pc')
    assert.equal(hello.room, api.HELLO_ROOM, 'every hello names the fixed room')
    assert.equal(typeof hello.pluginVersion, 'string')
    assert.deepEqual(hello.caps, ['drc.pagetunnel.v0'])
    assert.deepEqual(hello.join, { ticket: 'ticket-abc_1' })
    assert.equal(typeof hello.auth.sig, 'string')
    assert.equal(typeof hello.auth.pub, 'string')
    assert.deepEqual(hub.machines, [{ t: 'machine', id: identity.deviceId, name: 'office pc', capabilities: { 'page-tunnel': '0' } }])
    assert.deepEqual(events.states.map((s) => s.s), ['connecting', 'joined'])
    assert.equal(events.first('connecting')?.detail, 'joining the Hub with a ticket')
    assert.equal(events.joinEvents.length, 1)
    // The code binds the ticket and the key the hello carried (Q5): the Hub computes the same one at the take.
    assert.deepEqual(events.joinEvents[0], { machineId: identity.deviceId, name: 'office pc', matchCode: api.matchCode('ticket-abc_1', Buffer.from(hello.auth.pub, 'base64url')) })
    assert.deepEqual(JSON.parse(readFileSync(join(dir, 'hub-pin.json'), 'utf8')).hubWs, hub.url, 'the pin is the /tunnel url')
    const machine = JSON.parse(readFileSync(join(dir, 'machine.json'), 'utf8')) as { name: string }
    assert.equal(machine.name, 'office pc')
    assertNoSecrets(events.logs, 'ticket-abc_1')
  })
})

test('join by a bare ticket with hubWs, and no ticket; both name the fixed room', async () => {
  await scenario({ hubInput: 'ticket', join: 'bare-ticket-2' }, async ({ hub, events }) => {
    assert.equal(hub.hellos[0].hello.room, api.HELLO_ROOM)
    assert.deepEqual(hub.hellos[0].hello.join, { ticket: 'bare-ticket-2' })
    assert.equal(events.joinEvents[0].matchCode, api.matchCode('bare-ticket-2', Buffer.from(hub.hellos[0].hello.auth.pub, 'base64url')))
  })
  await scenario({}, async ({ hub, events }) => {
    assert.equal(hub.hellos[0].hello.join, undefined, 'no join without a ticket')
    assert.equal(hub.hellos[0].hello.room, api.HELLO_ROOM)
    assert.deepEqual(events.joinEvents[0], { machineId: hub.hellos[0].hello.deviceId, name: 'office pc', matchCode: '' })
  })
})

test('an HTTP stream: rewritten headers with the official cookie, head, data, end; set-cookie dropped', async () => {
  await scenario({}, async ({ hub, dsh }) => {
    get(hub, 1, '/api/hello?x=1')
    await hub.waitFor(() => hub.of('end', 1).length === 1, 4000, 'end of stream 1')
    const head = hub.of('head', 1)[0].head
    assert.equal(head.status, 200)
    // The gate keeps the header names and the end-to-end headers (Date) as DSH sent them; Node
    // lower-cases what the fake sets.
    const headers = head.headers.filter(([name]: [string]) => name !== 'Date')
    assert.deepEqual(headers, [
      ['content-type', 'application/json'],
      ['x-saw-host', dsh.origin.slice('http://'.length)],
      ['x-saw-origin', dsh.origin],
      ['x-saw-referer', dsh.origin + '/page'],
      ['x-saw-cookie', 'dsh-auth=cookie-generation-1'],
      ['x-saw-auth', 'undefined'],
      ['content-length', '26'],
    ])
    assert.match(head.headers.find(([name]: [string]) => name === 'Date')?.[1] ?? '', /^[A-Z][a-z]{2}, \d{2} [A-Z][a-z]{2} \d{4} /)
    assert.equal(text(hub.of('data', 1)[0].payload), '{"ok":true,"method":"GET"}')
    assert.deepEqual(hub.of('close', 1), [], 'a completed stream is not closed')
    assert.equal(dsh.minted, 1)
    const page = dsh.requests.find((r: any) => r.url === '/api/hello?x=1')
    assert.equal(page.headers['cookie'], 'dsh-auth=cookie-generation-1', 'the browser cookie does not travel')
    // The browser's hop-by-hop headers do not travel (headers.test.ts covers the rule); the
    // connection header here is Node's own keep-alive on the gate's agent.
    assert.equal(page.headers['connection'], 'keep-alive')
    assert.equal(page.headers['content-length'], '0', 'a bodiless request is an empty buffered body')
    assert.equal(page.headers['host'], dsh.origin.slice('http://'.length))
    assert.equal(dsh.requests[0].url, '/?token=' + dsh.token, 'the mint carries the token in its path only')
  })
})

test('a request whose content-length is reached is sent without waiting for end', async () => {
  await scenario({}, async ({ hub, dsh }) => {
    hub.send(open(1, 'POST', '/api/echo', [['content-length', '5']]))
    hub.send(data(1, 'hello'))
    await hub.waitFor(() => hub.of('end', 1).length === 1, 4000, 'the echo without an end frame')
    assert.equal(dsh.requests.find((r: any) => r.url === '/api/echo').body.toString(), 'hello')
    assert.equal(text(hub.of('data', 1)[0].payload), 'hello')
    hub.send({ type: 'end', stream: 1 })
    await sleep(100)
    assert.equal(dsh.requests.filter((r: any) => r.url === '/api/echo').length, 1, 'the late end changes nothing')
  })
})

test('a POST with a buffered body is replayed once after a stale cookie, for 401 and for a 303 to login', async () => {
  for (const staleMode of ['401', 'login'] as const) {
    await scenario({ dsh: { staleMode } }, async ({ hub, dsh, events }) => {
      get(hub, 1, '/api/hello')
      await hub.waitFor(() => hub.of('end', 1).length === 1)
      dsh.rotateCookie()
      hub.send(open(2, 'POST', '/api/echo', [['content-length', '5']]))
      hub.send(data(2, 'hello'))
      hub.send({ type: 'end', stream: 2 })
      await hub.waitFor(() => hub.of('end', 2).length === 1, 4000, 'end of the replayed stream')
      const echoes = dsh.requests.filter((r: any) => r.url === '/api/echo')
      assert.equal(echoes.length, 2, 'one stale answer, one replay')
      assert.equal(echoes[0].headers['cookie'], 'dsh-auth=cookie-generation-1')
      assert.equal(echoes[1].headers['cookie'], 'dsh-auth=cookie-generation-2')
      assert.equal(echoes[1].body.toString(), 'hello')
      assert.equal(echoes[1].headers['content-length'], '5')
      assert.equal(dsh.minted, 2)
      assert.equal(hub.of('head', 2)[0].head.status, 200)
      assert.equal(text(hub.of('data', 2)[0].payload), 'hello')
      assert.ok(events.logs.some((line) => line.includes('re-authenticating and retrying once')))
      assertNoSecrets(events.logs, dsh.token, 'cookie-generation')
    })
  }
})

test('a streamed (over 1 MiB) body is not replayed: its stale answer passes as it came', async () => {
  await scenario({}, async ({ hub, dsh }) => {
    get(hub, 1, '/api/hello')
    await hub.waitFor(() => hub.of('end', 1).length === 1)
    dsh.rotateCookie()
    hub.send(open(2, 'POST', '/api/echo', [['transfer-encoding', 'chunked']]))
    // Seventeen frames within maxDataBytes make 1 MiB + 64 KiB: past the buffered limit.
    for (let i = 0; i < 17; i++) hub.send(data(2, new Uint8Array(65536).fill(1)))
    hub.send({ type: 'end', stream: 2 })
    const head = await hub.waitFor(() => hub.of('head', 2)[0], 6000, 'the stale answer passes')
    assert.equal(head.head.status, 401)
    await hub.waitFor(() => hub.of('end', 2).length === 1, 4000, 'and ends')
    assert.equal(dsh.requests.filter((r: any) => r.url === '/api/echo').length, 1, 'no replay')
  })
})

test('inbound data is forwarded under the window and granted back as credit', async () => {
  await scenario({}, async ({ hub, dsh }) => {
    hub.send(open(1, 'POST', '/api/echo', [['content-length', '600000']]))
    const chunk = new Uint8Array(65536).fill(7)
    for (let i = 0; i < 9; i++) hub.send(data(1, chunk))
    hub.send(data(1, new Uint8Array(600000 - 9 * 65536).fill(7)))
    hub.send({ type: 'end', stream: 1 })
    await hub.waitFor(() => hub.of('end', 1).length === 1, 4000, 'the echo')
    assert.deepEqual(hub.of('credit', 1).map((f: any) => f.bytes), [8 * 65536], 'the window tops up once it is half used (after 8 frames), and 600000 bytes do not reach half again')
    const echo = dsh.requests.find((r: any) => r.url === '/api/echo')
    assert.equal(echo.body.byteLength, 600000)
    assert.equal(dataBytes(hub, 1), 600000)
  })
})

test('a big download goes out in pieces within maxDataBytes and waits for credit at the end of the window', async () => {
  await scenario({ hub: { ready: { maxDataBytes: 65536 } } }, async ({ hub }) => {
    get(hub, 1, '/api/big?size=600000')
    await hub.waitFor(() => dataBytes(hub, 1) >= MIB, 6000, 'one window of data')
    await sleep(150)
    assert.equal(dataBytes(hub, 1), MIB, 'exactly the initial credit, then it waits')
    assert.equal(hub.of('end', 1).length, 0)
    assert.equal(hub.of('head', 1)[0].head.headers.find(([name]: [string]) => name === 'content-length'), undefined, 'a chunked answer carries no content-length')
    for (const frame of hub.of('data', 1)) assert.ok(frame.payload.byteLength <= 65536)
    hub.send({ type: 'credit', stream: 1, bytes: MIB })
    await hub.waitFor(() => hub.of('end', 1).length === 1, 6000, 'the rest and the end')
    assert.equal(dataBytes(hub, 1), 1200000)
  })
})

/** The messages of one WebSocket stream as the Hub's browser side would see them: data-more pieces
 * joined, closed by the data frame that gives the kind. What the browser must never get is a
 * truncated message: the page's parser refuses the first one and drops the stream. */
function joinedMessages(hub: any, stream: number): { text: boolean; payload: Uint8Array }[] {
  const out: { text: boolean; payload: Uint8Array }[] = []
  let partial: Uint8Array[] = []
  for (const frame of hub.frames) {
    if ('stream' in frame && frame.stream !== stream) continue
    if (frame.type === 'data-more') partial.push(frame.payload)
    else if (frame.type === 'data') {
      const parts = [...partial, frame.payload]
      partial = []
      const whole = new Uint8Array(parts.reduce((n, p) => n + p.byteLength, 0))
      let at = 0
      for (const part of parts) { whole.set(part, at); at += part.byteLength }
      out.push({ text: frame.text, payload: whole })
    }
  }
  return out
}

const upgrade = (stream: number) => upgradeOpen(stream, [['connection', 'Upgrade'], ['sec-websocket-key', BROWSER_KEY], ['sec-websocket-version', '13']])

test('a WebSocket message over one frame reaches the Hub as data-more pieces closed by one data frame, and joins to the whole message', async () => {
  // 3 MiB + 12,345 bytes in 64 KiB frames: 48 full pieces and the last piece in the data frame.
  await scenario({ hub: { ready: { maxDataBytes: 65536, maxMessageBytes: 4 * MIB } } }, async ({ hub, dsh }) => {
    hub.send(upgrade(1))
    await hub.waitFor(() => hub.of('head', 1)[0]?.head.status === 101, 4000, 'the 101')
    const size = 3 * MIB + 12345
    const payload = new Uint8Array(size)
    for (let i = 0; i < size; i++) payload[i] = (i * 7 + 3) & 0xff
    dsh.wsSend(true, payload)
    // The first window carries 16 pieces; the rest waits for credit, as any data does.
    await hub.waitFor(() => hub.of('data-more', 1).length >= 16, 6000, 'the first window of pieces')
    for (const piece of hub.of('data-more', 1)) {
      assert.ok(piece.payload.byteLength <= 65536)
      assert.equal('text' in piece, false, 'a piece carries no text bit')
    }
    hub.send({ type: 'credit', stream: 1, bytes: 4 * MIB })
    const last = await hub.waitFor(() => hub.of('data', 1).find((f: any) => f.text === true), 8000, 'the final data frame')
    assert.ok(last.payload.byteLength <= 65536)
    const messages = joinedMessages(hub, 1)
    assert.equal(messages.length, 1, 'exactly one message, never a truncated one')
    assert.equal(messages[0].text, true, 'text, by the final frame')
    assert.equal(messages[0].payload.byteLength, size)
    assert.deepEqual(Buffer.from(messages[0].payload), Buffer.from(payload), 'byte for byte the message DSH sent')
    assert.equal(hub.of('close', 1).length, 0)
  })
})

test('a burst of small messages keeps every boundary when the credit left does not hold the next one: the next one goes out in pieces, it never waits', async () => {
  // Two 600 KiB messages back to back: the first leaves 424 KiB of the 1 MiB window, less than the
  // second. Before 2026-12-07 the second was cut at 424 KiB and sent as a data frame: a truncated
  // message on the browser side. Waiting for the credit instead is no way out: the Hub grants
  // credit when it receives a frame and the window is at half, so a gate that waits above half
  // with nothing sent waits for nothing. The second goes out as pieces of what the credit allows.
  await scenario({ hub: { ready: { maxMessageBytes: 4 * MIB } } }, async ({ hub, dsh }) => {
    hub.send(upgrade(1))
    await hub.waitFor(() => hub.of('head', 1)[0]?.head.status === 101, 4000, 'the 101')
    const first = new Uint8Array(600 * 1024).fill(1)
    const second = new Uint8Array(600 * 1024).fill(2)
    dsh.wsSend(true, first)
    dsh.wsSend(true, second)
    await hub.waitFor(() => joinedMessages(hub, 1).length === 1, 4000, 'the first message')
    // The second starts at once: 424 KiB of it as a piece, within the credit left; the rest
    // follows the grant that the piece itself earns.
    const piece = await hub.waitFor(() => hub.of('data-more', 1)[0], 4000, 'the first piece of the second message')
    assert.ok(piece.payload.byteLength <= 1024 * 1024 - first.byteLength, 'a piece stays within the credit left')
    assert.ok(piece.payload.byteLength > 0 && piece.payload.every((b: number) => b === 2), 'the piece is the start of the second message')
    assert.equal(joinedMessages(hub, 1).length, 1, 'the second message is not whole yet: it has no final data frame')
    // The fake Hub grants nothing by itself (the real one grants as it receives); grant as it would.
    hub.send({ type: 'credit', stream: 1, bytes: 2 * MIB })
    await hub.waitFor(() => joinedMessages(hub, 1).length === 2, 6000, 'the second message')
    const messages = joinedMessages(hub, 1)
    assert.equal(messages[0].payload.byteLength, first.byteLength)
    assert.equal(messages[1].payload.byteLength, second.byteLength)
    assert.ok(messages[1].payload.every((b: number) => b === 2), 'the second message is whole')
    assert.equal(messages[1].text, true, 'text, by its final frame')
    assert.equal(hub.of('close', 1).length, 0)
  })
})

test('against a Hub that announced no maxMessageBytes, a message the credit left does not hold closes the stream with limit instead of waiting', async () => {
  // Nothing is split for such a Hub, and the credit could never grow while the gate holds the
  // message: the Hub grants credit when it receives a frame. An explicit limit, never a hang.
  await scenario({ hub: { ready: { maxDataBytes: 1024 * 1024 } } }, async ({ hub, dsh }) => {
    hub.send(upgrade(1))
    await hub.waitFor(() => hub.of('head', 1)[0]?.head.status === 101, 4000, 'the 101')
    dsh.wsSend(true, new Uint8Array(600 * 1024).fill(1))
    await hub.waitFor(() => joinedMessages(hub, 1).length === 1, 4000, 'the first message, whole')
    // 600 KiB again: within one frame, over the 424 KiB of credit left.
    dsh.wsSend(true, new Uint8Array(600 * 1024).fill(2))
    const close = await hub.waitFor(() => hub.of('close', 1)[0], 4000, 'the limit close')
    assert.equal(close.reason.code, 'limit')
    assert.equal(hub.of('data-more', 1).length, 0, 'no piece to a Hub that takes none')
    assert.equal(joinedMessages(hub, 1).length, 1, 'nothing of the second message went out')
  })
})

test('against a Hub that announced no maxMessageBytes, a message is never split: it waits for the credit, and one over maxDataBytes closes the stream with limit', async () => {
  // Such a Hub closes the whole tunnel on a data-more frame, so the gate sends none.
  await scenario({ hub: { ready: { maxDataBytes: 65536 } } }, async ({ hub, dsh }) => {
    hub.send(upgrade(1))
    await hub.waitFor(() => hub.of('head', 1)[0]?.head.status === 101, 4000, 'the 101')
    dsh.wsSend(true, utf8('{"t":"one"}'))
    dsh.wsSend(true, utf8('{"t":"two"}'))
    await hub.waitFor(() => hub.of('data', 1).length === 2, 4000, 'two whole small messages')
    assert.equal(hub.of('data-more', 1).length, 0)
    assert.deepEqual(joinedMessages(hub, 1).map((m) => Buffer.from(m.payload).toString()), ['{"t":"one"}', '{"t":"two"}'])
    // A message over maxDataBytes cannot go as one frame to this Hub: an explicit limit, never a cut.
    dsh.wsSend(true, new Uint8Array(65536 + 1).fill(9))
    const close = await hub.waitFor(() => hub.of('close', 1)[0], 4000, 'the limit close')
    assert.equal(close.reason.code, 'limit')
    assert.equal(hub.of('data-more', 1).length, 0)
  })
})

test('a message over maxMessageBytes closes the stream with limit, and a piece boundary may cut a multi-byte character', async () => {
  await scenario({ hub: { ready: { maxDataBytes: 65536, maxMessageBytes: 128 * 1024 } } }, async ({ hub, dsh }) => {
    hub.send(upgrade(1))
    await hub.waitFor(() => hub.of('head', 1)[0]?.head.status === 101, 4000, 'the 101')
    // Every character is three bytes in UTF-8: a 65536-byte piece ends inside one.
    // 20,000 repeats make 120,000 bytes: over one 65,536-byte frame, under the 131,072-byte cap.
    const text = '\u4e2d\u6587'.repeat(20000)
    const payload = utf8(text)
    assert.ok(payload.byteLength > 65536 && payload.byteLength < 128 * 1024, String(payload.byteLength))
    dsh.wsSend(true, payload)
    await hub.waitFor(() => joinedMessages(hub, 1).length === 1, 6000, 'the whole message')
    const message = joinedMessages(hub, 1)[0]
    assert.equal(message.text, true)
    assert.equal(Buffer.from(message.payload).toString(), text, 'the character cut by a piece is whole again')
    assert.equal(hub.of('close', 1).length, 0)
    // Over the announced cap: an explicit limit, never a message the Hub cannot join.
    hub.send(upgrade(2))
    await hub.waitFor(() => hub.of('head', 2)[0]?.head.status === 101, 4000, 'the second 101')
    dsh.wsSend(true, new Uint8Array(128 * 1024 + 1).fill(9))
    const close = await hub.waitFor(() => hub.of('close', 2)[0], 4000, 'the limit close')
    assert.equal(close.reason.code, 'limit')
    assert.equal(hub.of('data', 2).length, 0, 'no piece of it was sent as a message')
  })
})

test('a close from the Hub mid-stream aborts the request to DSH silently', async () => {
  await scenario({}, async ({ hub, dsh }) => {
    get(hub, 1, '/api/never')
    await hub.waitFor(() => hub.of('data', 1).length === 1, 4000, 'the first chunk')
    hub.send({ type: 'close', stream: 1, reason: { code: 'revoked', message: 'gone' } })
    await expectSilence(hub, 200)
    assert.ok(dsh.aborted.includes('/api/never'), 'the upstream request was dropped')
  })
})

test('an upstream error after the head closes the stream with upstream_error', async () => {
  await scenario({}, async ({ hub }) => {
    get(hub, 1, '/api/broken')
    const close = await hub.waitFor(() => hub.of('close', 1)[0], 4000, 'the close')
    assert.deepEqual(close.reason, { code: 'upstream_error', message: 'DSH failed after its head' })
    assert.equal(hub.of('end', 1).length, 0)
  })
})

test('a refused WebSocket upgrade relays DSH\'s answer as the head', async () => {
  await scenario({ dsh: { refuseUpgrade: true } }, async ({ hub, dsh }) => {
    hub.send(upgradeOpen(1, [['connection', 'Upgrade'], ['sec-websocket-protocol', 'dsh.v1'], ['sec-websocket-extensions', 'permessage-deflate']]))
    await hub.waitFor(() => hub.of('end', 1).length === 1, 4000, 'the end')
    const head = hub.of('head', 1)[0].head
    assert.equal(head.status, 403)
    assert.equal(head.headers[0][0], 'Content-Type')
    const dial = dsh.upgrades[0].headers
    assert.equal(dial['host'], dsh.origin.slice('http://'.length))
    assert.equal(dial['connection'], 'Upgrade')
    assert.equal(dial['upgrade'], 'websocket')
    assert.equal(dial['sec-websocket-version'], '13')
    assert.equal(dial['sec-websocket-key'], BROWSER_KEY, "the browser's key travels")
    assert.equal(dial['origin'], dsh.origin)
    assert.equal(dial['cookie'], 'dsh-auth=cookie-generation-1')
    assert.equal(dial['sec-websocket-protocol'], 'dsh.v1')
    assert.equal(dial['sec-websocket-extensions'], undefined, 'no extension is forwarded')
  })
})

test('a WebSocket stream: 101 with the browser key\'s accept, both ways, the browser side finished', async () => {
  await scenario({}, async ({ hub, dsh }) => {
    hub.send(upgradeOpen(1, [['sec-websocket-protocol', 'dsh.v1']]))
    await hub.waitFor(() => hub.of('head', 1).length === 1, 4000, 'the 101')
    assert.deepEqual(hub.of('head', 1)[0].head, { status: 101, headers: [['sec-websocket-accept', acceptKey(BROWSER_KEY)], ['sec-websocket-protocol', 'dsh.v1'], ['upgrade', 'websocket'], ['connection', 'Upgrade']] })
    hub.send(data(1, 'browser-bin'))
    hub.send(data(1, 'browser-text', true))
    await dsh.waitFor(() => dsh.wsReceived.length === 2, 4000, 'the echo server got both')
    assert.deepEqual(dsh.wsReceived.map((m: any) => [m.text, text(m.payload)]), [[false, 'browser-bin'], [true, 'browser-text']])
    dsh.wsSend(false, utf8('dsh-bin'))
    dsh.wsSend(true, utf8('dsh-text'))
    await hub.waitFor(() => hub.of('data', 1).length === 4, 4000, 'both DSH messages')
    assert.deepEqual(hub.of('data', 1).slice(2).map((f: any) => [f.text, text(f.payload)]), [[false, 'dsh-bin'], [true, 'dsh-text']])
    dsh.wsPing(new Uint8Array([1, 2, 3]))
    hub.send({ type: 'end', stream: 1 })
    const close = await hub.waitFor(() => hub.of('close', 1)[0], 4000, 'the close')
    assert.deepEqual(close.reason, { code: 'aborted', message: 'the browser side finished' })
    assert.equal(dsh.wsOpen, 0, 'the DSH socket closed')
    assert.equal(hub.of('ping').length, 0, 'a protocol-level ping is answered on the socket, never on the tunnel')
  })
})

test('WebSocket endings: DSH closes, the Hub closes, the Hub closed the tunnel', async () => {
  await scenario({}, async ({ hub, dsh }) => {
    hub.send(upgradeOpen(1))
    await hub.waitFor(() => hub.of('head', 1).length === 1)
    dsh.wsClose(4000, 'bye')
    const closed = await hub.waitFor(() => hub.of('close', 1)[0], 4000, 'DSH closed')
    assert.deepEqual(closed.reason, { code: 'aborted', message: 'DSH closed the WebSocket: bye (4000)' })

    hub.send(upgradeOpen(2))
    await hub.waitFor(() => hub.of('head', 2).length === 1)
    hub.send({ type: 'close', stream: 2, reason: { code: 'revoked', message: 'gone' } })
    await expectSilence(hub)
    assert.equal(hub.of('close', 2).length, 0, 'nothing goes back for a stream the Hub closed')
    assert.equal(dsh.wsOpen, 0)
  })
})

test('the private header credential is set fresh on requests and on the WebSocket dial, never forwarded', async () => {
  await scenario({ auth: 'header', dsh: { requiredHeader: { name: 'x-dsh-auth', value: 'private-header-value-1' } } }, async ({ hub, dsh, events }) => {
    get(hub, 1, '/api/hello', [['x-dsh-auth', 'attacker-copy-000000']])
    await hub.waitFor(() => hub.of('end', 1).length === 1, 4000, 'the page')
    assert.equal(dsh.requests[0].headers['x-dsh-auth'], 'private-header-value-1')
    hub.send(upgradeOpen(2, [['x-dsh-auth', 'attacker-copy-000000']]))
    await hub.waitFor(() => hub.of('head', 2).length === 1, 4000, 'the 101')
    assert.equal(dsh.upgrades[0].headers['x-dsh-auth'], 'private-header-value-1')
    assert.equal(dsh.minted, 0, 'no cookie in header mode')
    assertNoSecrets(events.logs, 'private-header-value-1')
  })
})

test('heartbeat: pings every heartbeatMs, pongs keep the tunnel, text ping answered; no pong reconnects', async () => {
  await scenario({ hub: { ready: { heartbeatMs: 100 } } }, async ({ hub, events }) => {
    await hub.waitFor(() => hub.of('ping').length >= 2, 3000, 'two heartbeat pings')
    assert.equal(events.current, 'joined')
    assert.equal(hub.connections, 1)
    hub.sendText('{"t":"ping"}')
    await hub.waitFor(() => hub.texts.includes('{"t":"pong"}'), 2000, 'the text pong')
    hub.sendText('{"t":"unknown","x":1}')
    await sleep(100)
    assert.equal(events.current, 'joined', 'other text is ignored')
  })
  await scenario({ hub: { ready: { heartbeatMs: 100 }, answerPings: false } }, async ({ hub, events }) => {
    await events.waitFor('joined', 2, 6000)
    const offline = events.first('offline')
    assert.ok(offline?.detail?.includes('no pong'), offline?.detail)
    assert.equal(hub.connections, 2, 'a second connection after the backoff')
    assert.equal(hub.hellos.length, 2)
    assert.notEqual(hub.hellos[0].hello.auth.nonce, hub.hellos[1].hello.auth.nonce, 'a fresh hello')
  })
})

test('a lost tunnel reconnects after about a second with a fresh hello and the machine announced again', async () => {
  await scenario({ hub: { closeAfterReadyMs: 50 } }, async ({ hub, events }) => {
    await events.waitFor('joined', 2, 6000)
    const offline = events.first('offline')
    const again = events.states.filter((s) => s.s === 'joined')[1]
    assert.ok(offline && again)
    assert.ok(again.at - offline.at >= 950, 'the backoff is about a second: ' + (again.at - offline.at))
    assert.ok(again.at - offline.at < 2500, 'and not longer: ' + (again.at - offline.at))
    assert.equal(hub.connections, 2)
    assert.equal(hub.machines.length, 2, 'the machine is announced again')
    assert.equal(events.joinEvents.length, 2, 'joined is reported on every ready')
    assert.equal(events.states.map((s) => s.s).join(','), 'connecting,joined,offline,connecting,joined')
  })
})

test('a refused ticket ends at bad-ticket without a reconnect, sticky across stop(), and nothing leaks', async () => {
  await scenario({ join: 'ticket-bad-1', hub: { refuseJoin: 'unknown or expired' }, startState: 'bad-ticket', startTimeoutMs: 6000 }, async ({ gate, events, hub }) => {
    assert.ok(events.first('bad-ticket')?.detail?.includes('bad_join_ticket: unknown or expired'), events.first('bad-ticket')?.detail)
    await sleep(1300)
    assert.equal(hub.connections, 1, 'no reconnect after a refused ticket')
    assert.equal(hub.machines.length, 0)
    assertNoSecrets(events.logs, 'ticket-bad-1')
    await gate.stop()
    assert.equal(events.current, 'bad-ticket', 'the state the user must act on stays')
    assert.equal(gate.state, 'bad-ticket')
  })
})

test('a store_unavailable close (1013) is try-again: the gate joins with the same ticket on the next connection', async () => {
  await scenario({ join: 'ticket-retry-1', hub: { storeUnavailableFirst: 1 }, startState: 'joined', startTimeoutMs: 6000 }, async ({ events, hub }) => {
    const offline = events.first('offline')
    assert.ok(offline?.detail?.includes('could not reach its account store') && offline.detail.includes('store_unavailable (1013)'), offline?.detail)
    assert.equal(events.first('bad-ticket'), undefined, 'not a refused ticket')
    assert.equal(hub.connections, 2, 'one deferred hello, then the served one')
    assert.equal(hub.hellos[0].hello.join?.ticket, 'ticket-retry-1')
    assert.equal(hub.hellos[1].hello.join?.ticket, 'ticket-retry-1', 'the retry carries the same ticket')
    assertNoSecrets(events.logs, 'ticket-retry-1')
  })
})

test('a 1008 machine_revoked close ends the gate as revoked: no reconnect, the pin and the device key deleted', async () => {
  await scenario({ hubInput: 'link', join: 'ticket-revoked-1' }, async ({ gate, events, hub, dir }) => {
    assert.ok(existsSync(join(dir, 'hub-pin.json')) && existsSync(join(dir, 'identity.json')), 'a joined machine has both')
    hub.close(1008, 'machine_revoked: the machine was revoked on the Hub')
    await events.waitFor('revoked')
    const revoked = events.first('revoked')
    assert.ok(revoked?.detail?.includes('machine_revoked: the machine was revoked on the Hub (1008)'), revoked?.detail)
    assert.equal(existsSync(join(dir, 'hub-pin.json')), false, 'the pin is gone')
    assert.equal(existsSync(join(dir, 'identity.json')), false, 'the device key is gone')
    assert.ok(existsSync(join(dir, 'machine.json')), 'the name stays')
    await sleep(1500)
    assert.equal(hub.connections, 1, 'no reconnect after the backoff')
    assert.equal(events.count('offline'), 0, 'never offline: revoked is final')
    assert.equal(gate.state, 'revoked')
    assert.equal(gate.revokeAccess('7'), 'not-running')
    await gate.stop()
    assert.equal(events.current, 'revoked', 'stop() leaves the final state in place')
    assertNoSecrets(events.logs, 'ticket-revoked-1')
  })
})

test('access-revoked is reported; revokeAccess sends revoke-access on a ready tunnel, and keeps it for the next one while down', async () => {
  await scenario({}, async ({ gate, events, hub }) => {
    hub.sendText(JSON.stringify({ t: 'access-revoked', account: '42', name: 'Ann' }))
    await events.waitForRevokedAccess(1)
    assert.deepEqual(events.revokedAccess, [{ account: '42', name: 'Ann' }])
    hub.sendText(JSON.stringify({ t: 'access-revoked', account: 'x', name: 'Not an id' }))
    assert.throws(() => gate.revokeAccess('not-a-number'), TypeError)
    assert.equal(gate.revokeAccess('7'), 'sent')
    await hub.waitFor(() => hub.texts.includes('{"t":"revoke-access","account":"7"}'), 2000, 'revoke-access on the wire')
    await events.waitForRevokedAccess(2)
    assert.deepEqual(events.revokedAccess[1], { account: '7', name: 'Account 7' }, 'the Hub answers once the access is gone; the malformed notice was ignored')
    // The tunnel drops: a revocation asked meanwhile waits for the next tunnel-ready.
    hub.close(1001, 'test: the Hub went away')
    await events.waitFor('offline')
    assert.equal(gate.revokeAccess('8'), 'queued')
    await events.waitFor('joined', 2, 6000)
    await hub.waitFor(() => hub.texts.includes('{"t":"revoke-access","account":"8"}'), 2000, 'the kept revoke-access, sent at the next tunnel-ready')
    await events.waitForRevokedAccess(3)
    assert.equal(events.count('revoked'), 0, 'an account losing access does not end the gate')
  })
})

test('a refused hello ends offline without a reconnect, and stop() reports stopped', async () => {
  await scenario({ hub: { refuseHello: 'device not paired' }, startState: 'offline', startTimeoutMs: 6000 }, async ({ gate, events, hub }) => {
    assert.ok(events.first('offline')?.detail?.includes('REFUSED_HELLO: device not paired'), events.first('offline')?.detail)
    await sleep(1300)
    assert.equal(hub.connections, 1)
    await gate.stop()
    assert.equal(events.current, 'stopped')
  })
})

test('the pin: another Hub than the pinned one is hub-changed with no connection; a key the gate does not write is kept', async () => {
  const hub = new FakeHub({})
  await hub.start()
  const dsh = new FakeDsh()
  await dsh.start()
  const dir = newDir()
  const loopback = api.loopbackAuth.token({ token: async () => dsh.token }, dsh.origin)
  try {
    // A key neither the gate nor the plugin writes.
    writeFileSync(join(dir, 'machine.json'), JSON.stringify({ extra: 'kept' }))
    const first = new Events()
    const gate1 = api.startGate({ hub: hub.url, deviceKeyDir: dir, name: 'office pc', upstream: dsh.origin, loopback, log: (line: string) => first.log(line) }, first)
    await first.waitFor('joined')
    await gate1.stop()
    assert.equal(first.current, 'stopped')
    assert.deepEqual(JSON.parse(readFileSync(join(dir, 'hub-pin.json'), 'utf8')).hubWs, hub.url)

    const second = new Events()
    const gate2 = api.startGate({ hub: hub.url, deviceKeyDir: dir, name: 'office pc', upstream: dsh.origin, loopback, log: (line: string) => second.log(line) }, second)
    await second.waitFor('joined')
    assert.deepEqual(hub.hellos.map((h: any) => h.hello.room), [api.HELLO_ROOM, api.HELLO_ROOM], 'every hello names the fixed room')
    assert.ok(hub.hellos.every((h: any) => !('extra' in h.hello)), 'a key of machine.json is not sent')
    assert.deepEqual(JSON.parse(readFileSync(join(dir, 'machine.json'), 'utf8')), { extra: 'kept', name: 'office pc' }, 'the unknown key stays')
    assert.equal(hub.hellos[0].hello.deviceId, hub.hellos[1].hello.deviceId, 'the device key is created once')
    await gate2.stop()

    const other = new FakeHub({})
    await other.start()
    try {
      const changed = new Events()
      const gate3 = api.startGate({ hub: other.url, deviceKeyDir: dir, name: 'office pc', upstream: dsh.origin, loopback, log: (line: string) => changed.log(line) }, changed)
      assert.equal(gate3.state, 'hub-changed', 'decided before any connection')
      await sleep(200)
      assert.equal(other.connections, 0)
      assert.ok(changed.first('hub-changed')?.detail?.includes(other.url))
      await gate3.stop()
      await gate3.leave()
      assert.equal(changed.current, 'hub-changed', 'leave changes nothing either')
    } finally {
      await other.stop()
    }
  } finally {
    await dsh.stop()
    await hub.stop()
    rmSync(dir, { recursive: true, force: true })
  }
})

test('over maxStreams, an over-limit frame and a malformed frame', async () => {
  await scenario({ hub: { ready: { maxStreams: 1, maxHeaderBytes: 1024, maxDataBytes: 8 } } }, async ({ hub, events }) => {
    get(hub, 1, '/api/hello')
    await hub.waitFor(() => hub.of('head', 1).length === 1, 4000, 'the one allowed stream')
    get(hub, 2, '/api/hello')
    const limit = await hub.waitFor(() => hub.of('close', 2)[0], 3000, 'over maxStreams')
    assert.deepEqual(limit.reason, { code: 'limit', message: 'over maxStreams 1' })
    hub.sendRaw(encodeOpen(open(3, 'GET', '/api/hello', [['x-big', 'x'.repeat(1500)]])))
    const overHeader = await hub.waitFor(() => hub.of('close', 3)[0], 3000, 'over maxHeaderBytes')
    assert.deepEqual(overHeader.reason, { code: 'limit', message: 'open over maxHeaderBytes 1024' })
    hub.send(data(1, new Uint8Array(9)))
    const overData = await hub.waitFor(() => hub.of('close', 1)[0], 3000, 'over maxDataBytes')
    assert.deepEqual(overData.reason, { code: 'limit', message: 'data over maxDataBytes 8' })
    const before = hub.frames.length
    hub.sendRaw(new Uint8Array([0xff, 0, 0, 0, 1, 1, 2, 3]))
    hub.sendRaw(new Uint8Array([4, 0, 0, 0, 99]))
    await sleep(150)
    assert.equal(hub.frames.length, before, 'a frame the codec refuses for other reasons is ignored')
    assert.equal(events.current, 'joined')
  })
})

test('stop() ends the tunnel and every stream', async () => {
  await scenario({}, async ({ gate, events, hub, dsh }) => {
    get(hub, 1, '/api/never')
    await hub.waitFor(() => hub.of('data', 1).length === 1, 4000, 'the first chunk')
    await gate.stop()
    assert.equal(events.current, 'stopped')
    assert.equal(gate.state, 'stopped')
    await dsh.waitFor(() => dsh.aborted.includes('/api/never'), 2000, 'the dropped request')
    assert.equal(hub.of('end', 1).length, 0)
  })
})

test('machine-confirmed after a join: the confirmed event (a number, or null for never); the state stays joined', async () => {
  await scenario({ hubInput: 'link', join: 'ticket-abc_1', hub: { confirmAfterReadyMs: 100 } }, async ({ events }) => {
    await events.waitForConfirm(1)
    assert.deepEqual(events.confirmEvents, [{ grantExpiresAtMs: DEFAULT_GRANT_EXPIRES_AT_MS }])
    assert.equal(events.current, 'joined', 'the joined state is unchanged')
    assert.equal(events.joinEvents.length, 1)
    assert.ok(events.logs.some((line) => line.includes('confirmed the join (grant expires at 2030-01-01T00:00:00.000Z)')), 'the log names the expiry')
    assertNoSecrets(events.logs, 'ticket-abc_1')
  })
  await scenario({ hubInput: 'ticket', join: 'bare-ticket-2', hub: { confirmAfterReadyMs: 100, confirmGrantExpiresAtMs: null } }, async ({ events, hub }) => {
    await events.waitForConfirm(1)
    assert.deepEqual(events.confirmEvents, [{ grantExpiresAtMs: null }])
    assert.ok(events.logs.some((line) => line.includes('grant never expires')))
    hub.sendText('{"t":"machine-confirmed"}')
    hub.sendText('{"t":"machine-confirmed","grantExpiresAtMs":"soon"}')
    hub.sendText('{"t":"something-new","x":1}')
    await sleep(150)
    assert.equal(events.confirmEvents.length, 1, 'a malformed expiry and an unknown text frame are ignored')
    assert.ok(events.logs.some((line) => line.includes('without a grantExpiresAtMs')))
    assert.equal(events.current, 'joined')
  })
})

test('machine-confirmed without a join ticket is ignored', async () => {
  await scenario({ hub: { confirmAfterReadyMs: 100 } }, async ({ events }) => {
    await sleep(400)
    assert.deepEqual(events.confirmEvents, [])
    assert.ok(events.logs.some((line) => line.includes('machine-confirmed from the Hub without a join: ignored')))
    assert.equal(events.current, 'joined')
  })
})

test('leave(): machine-leave after tunnel-ready, the Hub closes 1008 machine_left, the gate is stopped', async () => {
  await scenario({ hubInput: 'link', join: 'ticket-abc_1' }, async ({ gate, events, hub }) => {
    const leftAt = Date.now()
    await gate.leave()
    const doneAt = Date.now()
    assert.deepEqual(hub.leaves, ['{"t":"machine-leave"}'], 'the frame the contract spells')
    assert.equal(hub.closes.length, 1)
    assert.equal(hub.closes[0].code, 1008)
    assert.equal(hub.closes[0].reason, 'machine_left')
    assert.ok(hub.closes[0].at >= leftAt && doneAt >= hub.closes[0].at, 'leave resolved after the Hub closed the tunnel')
    assert.ok(doneAt - leftAt < 3000, 'long before the 5 s fallback: ' + (doneAt - leftAt) + ' ms')
    assert.equal(events.current, 'stopped')
    assert.equal(gate.state, 'stopped')
    assert.deepEqual(events.states.map((s) => s.s), ['connecting', 'joined', 'stopped'], 'no offline between joined and stopped')
    assert.ok(events.logs.some((line) => line.includes('this machine left')))
    await sleep(1200)
    assert.equal(hub.connections, 1, 'no reconnect after leaving')
    // The Hub closed first; the gate's own close (1000, "the gate stopped") never came. What the
    // fake sees is the WebSocket close handshake echoing the Hub's code.
    assert.ok(!hub.clientCloses.some((c: { code: number; reason: string }) => c.reason === 'the gate stopped'), 'the gate did not close the tunnel itself')
    assert.deepEqual(hub.clientCloses.map((c: { code: number }) => c.code), [1008], 'the close handshake echoes the Hub\'s code')
  })
})

test('leave() without a tunnel just stops: nothing is sent and nothing reconnects', async () => {
  const dsh = new FakeDsh()
  await dsh.start()
  const dir = newDir()
  const events = new Events()
  const gate = api.startGate({ hub: 'ws://127.0.0.1:1/tunnel', deviceKeyDir: dir, name: 'office pc', upstream: dsh.origin, loopback: api.loopbackAuth.header('x-dsh-auth', 'private-header-value-1') }, events)
  try {
    await events.waitFor('offline')
    assert.ok(events.first('offline')?.detail?.includes('cannot reach the Hub'))
    const leftAt = Date.now()
    await gate.leave()
    assert.ok(Date.now() - leftAt < 1000, 'nothing to wait for')
    assert.equal(events.current, 'stopped')
    assert.equal(gate.state, 'stopped')
    await sleep(1200)
    assert.equal(events.count('connecting'), 1, 'the backoff loop ended instead of reconnecting')
    assert.deepEqual(events.states.map((s) => s.s), ['connecting', 'offline', 'stopped'])
  } finally {
    await gate.stop()
    await dsh.stop()
    rmSync(dir, { recursive: true, force: true })
  }
})

test('options that cannot work throw TypeError before anything connects', async () => {
  const dsh = new FakeDsh()
  await dsh.start()
  const dir = newDir()
  const events = new Events()
  const base = { deviceKeyDir: dir, name: 'office pc', upstream: dsh.origin, loopback: api.loopbackAuth.header('x', 'y') }
  try {
    assert.throws(() => api.startGate({ ...base, hub: 'just-a-ticket' }, events), TypeError)
    assert.throws(() => api.startGate({ ...base, hub: 'ftp://hub/tunnel' }, events), TypeError)
    assert.throws(() => api.startGate({ ...base, hub: 'ws://hub.example/tunnel' }, events), /TLS only/, 'a Hub on another machine is dialled over wss:// only')
    assert.throws(() => api.startGate({ ...base, hub: 'ticket-1', hubWs: 'ws://10.0.0.5:50590' }, events), /TLS only/)
    assert.throws(() => api.startGate({ ...base, hub: 'ws://127.0.0.1:1/tunnel', upstream: 'http://example.com:3084' }, events), TypeError)
    assert.throws(() => api.startGate({ ...base, hub: 'ws://127.0.0.1:1/tunnel', join: 'not a link' }, events), TypeError)
    assert.throws(() => api.startGate({ ...base, hub: 'ws://127.0.0.1:1/tunnel', name: '' }, events), TypeError)
    assert.deepEqual(events.states, [])
  } finally {
    await dsh.stop()
    rmSync(dir, { recursive: true, force: true })
  }
})

/** Encode an open frame as the contract spells it (independent of the gate's own codec). */
function encodeOpen(frame: any): Uint8Array {
  const payload = new TextEncoder().encode(JSON.stringify({ method: frame.request.method, path: frame.request.path, headers: frame.request.headers }))
  const out = new Uint8Array(5 + payload.byteLength)
  out[0] = 1
  new DataView(out.buffer).setUint32(1, frame.stream, false)
  out.set(payload, 5)
  return out
}
