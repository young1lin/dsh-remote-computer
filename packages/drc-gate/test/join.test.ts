// parseJoin (bare codes, the Hub's add-machine url, pasted text), the tunnel url derivation,
// and the match code pinned against Node's own sha256.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { bundle, testDir } from './helpers/bundle.ts'

const api = await bundle('../src/index.ts')

test('a bare code', () => {
  assert.deepEqual(api.parseJoin('abc_DEF-123'), { ticket: 'abc_DEF-123' })
  assert.deepEqual(api.parseJoin('  abc123  \n'), { ticket: 'abc123' })
})

test('the Hub add-machine url: ticket, key id and the ws url of its origin; the Room of an earlier link is ignored', () => {
  assert.deepEqual(api.parseJoin('https://hub.example.com/add#ticket=t1'), { ticket: 't1', hubWs: 'wss://hub.example.com' })
  assert.deepEqual(api.parseJoin('http://localhost:50591/add#ticket=abc123&room=Office&hub=deadbeef'), { ticket: 'abc123', hubWs: 'ws://localhost:50591', hubKeyId: 'deadbeef' })
  assert.equal(api.parseJoin('wss://hub.example.com:8443/tunnel#ticket=t2').hubWs, 'wss://hub.example.com:8443')
})

test('pasted text with prose and whitespace around the link', () => {
  const pasted = 'Join this machine from the Hub:\n\n  https://hub.example.com/add#ticket=t9&room=Work&hub=k1\n  (valid for ten minutes)'
  assert.deepEqual(api.parseJoin(pasted), { ticket: 't9', hubWs: 'wss://hub.example.com', hubKeyId: 'k1' })
  assert.deepEqual(api.parseJoin('ticket=t7&room=Lab'), { ticket: 't7' })
  assert.deepEqual(api.parseJoin('https://hub.example.com/add?ticket=t5&room=Q#'), { ticket: 't5', hubWs: 'wss://hub.example.com' })
})

test('a Hub on another machine is reached over TLS only: its http:// link is refused without the ticket, a loopback Hub keeps http', () => {
  for (const link of ['http://hub.example.com/add#ticket=secret_ticket_1', 'ws://192.168.1.20:50590/tunnel#ticket=secret_ticket_1', 'Join: http://[2001:db8::1]:8080/add#ticket=secret_ticket_1']) {
    assert.throws(() => api.parseJoin(link), (error: Error) => error instanceof TypeError && /TLS only/.test(error.message) && !error.message.includes('secret_ticket_1'), link)
  }
  assert.equal(api.parseJoin('http://127.0.0.1:50590/add#ticket=t').hubWs, 'ws://127.0.0.1:50590')
  assert.equal(api.parseJoin('http://[::1]:50590/add#ticket=t').hubWs, 'ws://[::1]:50590')
  assert.equal(api.parseJoin('https://192.168.1.20/add#ticket=t').hubWs, 'wss://192.168.1.20')
})

test('garbage throws TypeError', () => {
  for (const garbage of ['', '   ', 'not a link at all', 'ticket=', 'https://hub.example.com/add#room=Only']) {
    assert.throws(() => api.parseJoin(garbage), TypeError, JSON.stringify(garbage))
  }
  assert.throws(() => api.parseJoin(42 as unknown as string), TypeError)
})

test('the match code binds the ticket and the device key: the contract vectors the Hub and the Rust gate run', () => {
  const vectors = JSON.parse(readFileSync(resolve(testDir, '../../../crates/page-tunnel/vectors/match-code-v0.json'), 'utf8')) as { protocol: string; cases: { ticket: string; publicKeyHex: string; code: string }[] }
  assert.equal(vectors.protocol, 'page-tunnel/0')
  assert.ok(vectors.cases.length >= 4)
  for (const entry of vectors.cases) {
    assert.equal(api.matchCode(entry.ticket, Buffer.from(entry.publicKeyHex, 'hex')), entry.code, entry.ticket)
  }
  const ticket = 'A'.repeat(43)
  assert.notEqual(api.matchCode(ticket, new Uint8Array(32).fill(0x11)), api.matchCode(ticket, new Uint8Array(32).fill(0x22)), 'another key, another code')
  assert.match(api.matchCode('anything', new Uint8Array(32)), /^[0-9]{6}$/)
  assert.throws(() => api.matchCode(ticket, new Uint8Array(31)), TypeError, 'a key is 32 bytes')
})
