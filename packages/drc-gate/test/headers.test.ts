// The header rules of crates/gate/src/headers.rs (its tests, ported): what a request to DSH
// keeps, drops and rewrites; what the browser gets back; the 101 headers; the framing.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { bundle } from './helpers/bundle.ts'

const h = await bundle('../src/headers.ts')
const of = { host: '127.0.0.1', port: 3084 }

test('a request to DSH keeps the browser headers but cookie, host, origin, referer, expect, the framing and the hop-by-hop ones', () => {
  const browser = [
    ['Host', 'office-pc.local'],
    ['Cookie', 'browser=1'],
    ['Origin', 'http://office-pc.local'],
    ['Referer', 'http://office-pc.local/page?x=1'],
    ['Accept', 'text/html'],
    ['Accept', '*/*'],
    ['Connection', 'keep-alive'],
    ['Keep-Alive', 'timeout=5'],
    ['Transfer-Encoding', 'chunked'],
    ['Content-Length', '3'],
    ['Expect', '100-continue'],
    ['Sec-WebSocket-Key', 'abc'],
    ['X-Custom', 'yes'],
  ]
  const out = h.upstreamRequestHeaders(browser, of)
  assert.deepEqual(out, [
    ['Accept', 'text/html'],
    ['Accept', '*/*'],
    ['X-Custom', 'yes'],
    ['host', '127.0.0.1:3084'],
    ['origin', 'http://127.0.0.1:3084'],
    ['referer', 'http://127.0.0.1:3084/page?x=1'],
  ])
})

test('the response to the browser drops set-cookie, set-cookie2, the framing and the hop-by-hop headers (the stream puts content-length back from the framing)', () => {
  const upstream = [
    ['Content-Type', 'text/html'],
    ['Set-Cookie', 'dsh-auth=secret'],
    ['Set-Cookie2', 'x=1'],
    ['Transfer-Encoding', 'chunked'],
    ['Connection', 'keep-alive'],
    ['Keep-Alive', 'timeout=5'],
    ['Content-Length', '10'],
    ['X-Frame-Options', 'DENY'],
  ]
  assert.deepEqual(h.downstreamResponseHeaders(upstream), [
    ['Content-Type', 'text/html'],
    ['X-Frame-Options', 'DENY'],
  ])
  assert.deepEqual(h.applyFraming(h.downstreamResponseHeaders(upstream), h.responseFraming(upstream)), [
    ['Content-Type', 'text/html'],
    ['X-Frame-Options', 'DENY'],
    ['content-length', '10'],
  ], 'content-length from the framing, never transfer-encoding')
  assert.deepEqual(h.applyFraming([['Content-Type', 'x']], { kind: 'unknown' }), [['Content-Type', 'x']])
})

test('the 101 to the browser carries accept and protocol, upgrade and connection, never extensions', () => {
  const upstream101 = [
    ['Upgrade', 'websocket'],
    ['Connection', 'Upgrade'],
    ['Sec-WebSocket-Accept', 's3pPLMBiTxaQ9kYGzzhZRbK+xOo='],
    ['Sec-WebSocket-Protocol', 'dsh.v1'],
    ['Sec-WebSocket-Extensions', 'permessage-deflate'],
    ['X-Extra', '1'],
  ]
  assert.deepEqual(h.upgradeResponseHeaders(upstream101), [
    ['sec-websocket-accept', 's3pPLMBiTxaQ9kYGzzhZRbK+xOo='],
    ['sec-websocket-protocol', 'dsh.v1'],
    ['upgrade', 'websocket'],
    ['connection', 'Upgrade'],
  ])
})

test('the upgrade of an open is the upgrade header alone (the Hub strips connection)', () => {
  assert.equal(h.isWebsocketUpgrade([['upgrade', 'WebSocket']]), true)
  assert.equal(h.isWebsocketUpgrade([['Upgrade', 'websocket'], ['Connection', 'Upgrade']]), true)
  assert.equal(h.isWebsocketUpgrade([['connection', 'Upgrade']]), false)
  assert.equal(h.isWebsocketUpgrade([['upgrade', 'h2c']]), false)
})

test('the referer is rewritten to the loopback listener, keeping path and query; none when the browser sent none', () => {
  assert.equal(h.rewrittenReferer([['referer', 'http://office-pc.local/a/b?c=d#e']], of), 'http://127.0.0.1:3084/a/b?c=d#e')
  assert.equal(h.rewrittenReferer([], of), undefined)
})

test('a response is framed by content-length or read to the end; a request body may also be absent', () => {
  assert.deepEqual(h.responseFraming([['content-length', '12']]), { kind: 'known', length: 12 })
  assert.deepEqual(h.responseFraming([['transfer-encoding', 'chunked']]), { kind: 'unknown' })
  assert.deepEqual(h.responseFraming([]), { kind: 'unknown' }, 'a response without content-length is read to the end')
  assert.deepEqual(h.responseFraming([['content-length', 'abc']]), { kind: 'unknown' })
  assert.deepEqual(h.requestFraming([]), { kind: 'none' })
  assert.deepEqual(h.requestFraming([['transfer-encoding', 'chunked']]), { kind: 'unknown' })
  assert.deepEqual(h.requestFraming([['content-length', '3']]), { kind: 'known', length: 3 })
})

test('a header record joins a repeated name and drops a header with a newline in it', () => {
  assert.deepEqual(h.toRecord([['Accept', 'a/b'], ['accept', 'c/d'], ['X-Bad', 'x\ny']]), { accept: 'a/b, c/d' })
  assert.deepEqual(h.HOP_BY_HOP, ['connection', 'keep-alive', 'proxy-authenticate', 'proxy-authorization', 'te', 'trailer', 'transfer-encoding', 'upgrade', 'proxy-connection'])
})
