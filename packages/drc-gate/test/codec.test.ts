// The codec against the golden vectors of crates/page-tunnel/vectors/v0.json (decoded and
// re-encoded byte for byte), the refusals in the contract's order, the credit vectors of the
// Rust codec's tests, and the text frames of the connection phase.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { randomBytes } from 'node:crypto'
import { bundle, testDir } from './helpers/bundle.ts'

interface VectorCase {
  name: string
  type?: string
  stream?: number
  hex: string
  error?: string
  limits?: { maxHeaderBytes: number; maxDataBytes: number }
}

const vectors = JSON.parse(readFileSync(resolve(testDir, '../../../crates/page-tunnel/vectors/v0.json'), 'utf8')) as { protocol: string; cases: VectorCase[] }
const { decode, decodeWithLimits, encode, peek } = await bundle('../src/codec/frame.ts')
const { Credit } = await bundle('../src/codec/credit.ts')
const { DEFAULT_HEARTBEAT_MS, DEFAULT_MAX_DATA_BYTES, DEFAULT_MAX_HEADER_BYTES, DEFAULT_MAX_STREAMS, DEFAULT_INITIAL_CREDIT } = await bundle('../src/codec/limits.ts')
const { headerValues, parseCloseReason, parseOpenRequest, parseResponseHead } = await bundle('../src/codec/payload.ts')
const connection = await bundle('../src/codec/connection.ts')
const MIB = 1 << 20

const fromHex = (hex: string): Uint8Array => Uint8Array.from(hex.match(/../g) ?? [], (pair) => parseInt(pair, 16))
const toHex = (bytes: Uint8Array): string => Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('')

test('the vectors file is the one this codec ports', () => {
  assert.equal(vectors.protocol, 'page-tunnel/0')
  assert.equal(vectors.cases.length, 45, 'the vectors file grew to 45 with the data-more cases (2026-12-07)')
})

test('every valid vector decodes to its type and stream and re-encodes byte for byte', () => {
  const valid = vectors.cases.filter((c) => c.error === undefined)
  for (const vector of valid) {
    const bytes = fromHex(vector.hex)
    const decoded = decode(bytes)
    assert.ok(decoded.ok, vector.name + ': ' + JSON.stringify(decoded))
    assert.equal(decoded.value.type, vector.type, vector.name)
    if ('stream' in decoded.value) assert.equal(decoded.value.stream, vector.stream, vector.name)
    assert.equal(toHex(encode(decoded.value)), vector.hex, vector.name + ' re-encoded')
  }
})

test('every invalid vector fails with its error kind, and decode never throws', () => {
  const invalid = vectors.cases.filter((c) => c.error !== undefined)
  for (const vector of invalid) {
    const bytes = fromHex(vector.hex)
    let outcome: { ok: boolean; error?: { kind?: string } } | undefined
    assert.doesNotThrow(() => {
      outcome = vector.limits === undefined ? decode(bytes) : decodeWithLimits(bytes, vector.limits)
    }, vector.name)
    assert.ok(outcome && !outcome.ok, vector.name + ' should fail')
    assert.equal(outcome.error?.kind, vector.error, vector.name + ': ' + JSON.stringify(outcome.error))
  }
})

test('the limit cases are about the limits (checked before the payload is parsed) and name the type and the max', () => {
  const limits = { maxHeaderBytes: 16, maxDataBytes: 8 }
  for (const vector of vectors.cases.filter((c) => c.error === 'limit')) {
    const bytes = fromHex(vector.hex)
    const unlimited = decode(bytes)
    assert.notEqual(unlimited.ok ? 'ok' : unlimited.error.kind, 'limit', vector.name + ' is not a limit case without limits')
    const refused = decodeWithLimits(bytes, limits)
    assert.ok(!refused.ok, vector.name)
    assert.equal(refused.error.kind, 'limit')
    assert.equal(refused.error.ty, vector.type)
    // A data frame and a data-more piece are bounded by maxDataBytes, an open by maxHeaderBytes.
    assert.equal(refused.error.max, vector.type === 'data' || vector.type === 'data-more' ? 8 : 16) 
  }
})

test('random garbage never throws and is refused', () => {
  for (let i = 0; i < 300; i++) {
    const bytes = randomBytes(1 + Math.floor(Math.random() * 40))
    assert.doesNotThrow(() => {
      const decoded = decode(bytes)
      if (decoded.ok) assert.equal(toHex(encode(decoded.value)), toHex(bytes))
    })
  }
})

test('peek names the stream of a frame the decoder refuses', () => {
  const over = fromHex('0300000009deadbeef00')
  assert.deepEqual(peek(over), { ok: true, value: { type: 'data', text: false, stream: 9 } })
  const textBitOnOpen = vectors.cases.find((c) => c.name === 'text bit on an open')
  assert.ok(textBitOnOpen)
  assert.equal(peek(fromHex(textBitOnOpen.hex)).ok, false)
  assert.equal(peek(new Uint8Array(3)).ok, false)
})

test('credit follows the Rust codec test vectors', () => {
  // the_window_starts_full_and_grants_at_half
  const window = new Credit(MIB)
  assert.equal(window.initial, MIB)
  assert.equal(window.available, MIB)
  assert.equal(window.needsMore, false)
  assert.equal(window.consume(MIB / 2 - 1), undefined)
  assert.equal(window.needsMore, false, 'one byte short of half')
  assert.equal(window.consume(1), undefined)
  assert.equal(window.needsMore, true, 'exactly half consumed')
  assert.equal(window.takeGrant(), MIB / 2)
  assert.equal(window.available, MIB, 'topped back up to the initial credit')
  assert.equal(window.takeGrant(), undefined, 'nothing to grant until half is consumed again')
  // consuming_more_than_available_is_refused_and_changes_nothing
  const hundred = new Credit(100)
  assert.deepEqual(hundred.consume(101), { kind: 'insufficient', available: 100, requested: 101 })
  assert.equal(hundred.available, 100)
  assert.equal(hundred.consume(100), undefined)
  assert.equal(hundred.available, 0)
  assert.equal(hundred.needsMore, true)
  assert.deepEqual(hundred.consume(1), { kind: 'insufficient', available: 0, requested: 1 })
  assert.equal(hundred.consume(0), undefined)
  assert.equal(hundred.available, 0)
  // grants_add_up_and_never_overflow (MAX_SAFE_INTEGER where the Rust counter is u64::MAX)
  const edge = new Credit(Number.MAX_SAFE_INTEGER - 10)
  assert.deepEqual(edge.grant(11), { kind: 'overflow' })
  assert.equal(edge.available, Number.MAX_SAFE_INTEGER - 10, 'unchanged by the refusal')
  assert.equal(edge.grant(10), undefined)
  assert.equal(edge.available, Number.MAX_SAFE_INTEGER)
  assert.deepEqual(edge.grant(1), { kind: 'overflow' })
  assert.equal(edge.grant(0), undefined)
  // many_small_consumes_add_up_to_one_grant_per_half_window
  const thousands = new Credit(1000)
  const grants: number[] = []
  for (let i = 0; i < 2500; i++) {
    assert.equal(thousands.consume(1), undefined)
    const amount = thousands.takeGrant()
    if (amount !== undefined) grants.push(amount)
  }
  assert.deepEqual(grants, [500, 500, 500, 500, 500])
  assert.equal(thousands.available, 1000, 'the last grant topped the window up again')
  // odd_and_zero_windows_do_not_wrap
  const odd = new Credit(5)
  assert.equal(odd.consume(3), undefined)
  assert.equal(odd.needsMore, true, '2 <= 5 / 2')
  assert.equal(odd.takeGrant(), 3)
  assert.equal(odd.available, 5)
  assert.equal(odd.consume(2), undefined)
  assert.equal(odd.needsMore, false, '3 > 5 / 2')
  assert.equal(odd.takeGrant(), undefined)
  const zero = new Credit(0)
  assert.equal(zero.needsMore, true)
  assert.equal(zero.takeGrant(), undefined, 'an empty window has nothing to grant')
  assert.deepEqual(zero.consume(1), { kind: 'insufficient', available: 0, requested: 1 })
  assert.equal(zero.grant(5), undefined)
  assert.equal(zero.available, 5)
  assert.equal(zero.needsMore, false)
  assert.equal(new Credit(1).initial, 1)
})

test('the defaults are the contract\'s', () => {
  assert.equal(DEFAULT_INITIAL_CREDIT, 1 << 20)
  assert.equal(DEFAULT_MAX_STREAMS, 256)
  assert.equal(DEFAULT_MAX_HEADER_BYTES, 65536)
  assert.equal(DEFAULT_MAX_DATA_BYTES, 1 << 20)
  assert.equal(DEFAULT_HEARTBEAT_MS, 15000)
})

test('payload parsers refuse what the contract requires', () => {
  assert.deepEqual(headerValues([['Set-Cookie', 'a'], ['set-cookie', 'b'], ['X', 'c']], 'SET-COOKIE'), ['a', 'b'])
  assert.equal(parseOpenRequest('{"method":"GET","path":"/x","headers":{"a":"b"}}').ok, false, 'object headers')
  assert.equal(parseOpenRequest('{"method":"GET","path":"/x","headers":[["a"]]}' ).ok, false, 'a pair of one')
  assert.equal(parseOpenRequest('{"method":"GET","headers":[]}').ok, false, 'no path')
  assert.ok(parseOpenRequest('{"method":"GET","path":"/x","headers":[],"extra":1}').ok, 'unknown fields are ignored')
  assert.equal(parseResponseHead('{"status":65536,"headers":[]}').ok, false, 'status outside u16')
  assert.equal(parseResponseHead('{"status":"200","headers":[]}').ok, false, 'status as text')
  assert.ok(parseCloseReason('{"code":"limit","message":"over"}').ok)
  assert.equal(parseCloseReason('{"code":"nope","message":"over"}').ok, false)
  assert.equal(parseCloseReason('{"code":"limit"}').ok, false, 'message required')
})

test('the connection messages have the contract\'s shape', () => {
  assert.equal(connection.VERSION, 'page-tunnel/0')
  assert.equal(connection.CAPABILITY, 'drc.pagetunnel.v0')
  assert.equal(JSON.stringify(connection.machineMessage('dsh-abc', 'office pc', { pageTunnel: '0' })), '{"t":"machine","id":"dsh-abc","name":"office pc","capabilities":{"pageTunnel":"0"}}')
  assert.deepEqual(connection.tunnelReady(), { t: 'tunnel-ready', heartbeatMs: 15000, maxStreams: 256, maxHeaderBytes: 65536, maxDataBytes: 1048576 })
  assert.deepEqual(connection.limitsOf(connection.tunnelReady()), { maxHeaderBytes: 65536, maxDataBytes: 1048576 })
  assert.equal(connection.parseTunnelReady({ t: 'tunnel-ready', heartbeatMs: 0, maxStreams: 1, maxHeaderBytes: 1, maxDataBytes: 1 }).ok, false)
  assert.equal(connection.parseTunnelReady({ t: 'tunnel-ready', heartbeatMs: 1, maxStreams: '1', maxHeaderBytes: 1, maxDataBytes: 1 }).ok, false)
  const parsed = connection.parseConnectionMessage('{"t":"tunnel-ready","heartbeatMs":10,"maxStreams":2,"maxHeaderBytes":16,"maxDataBytes":8}')
  assert.ok(parsed.ok && parsed.value.t === 'tunnel-ready')
  assert.equal(connection.parseConnectionMessage('{"t":"other"}').ok, false)
  assert.equal(connection.parseConnectionMessage('nope').ok, false)
})
