// The two loopback credentials: the official cookie minted from a token (re-minted once after
// a stale answer), and the plugin's private header set fresh on every request; and that no
// secret survives the redactor.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { bundle } from './helpers/bundle.ts'

// One bundle: the auth and the redactor under test must be the same module instances.
const { loopbackAuth, isStaleAnswer, sharedRedactor } = await bundle('helpers/entry-auth.ts')

function fakeFetch(script: ((url: string, init: RequestInit) => Response)[]): { fetch: typeof fetch; calls: { url: string; init: RequestInit }[] } {
  const calls: { url: string; init: RequestInit }[] = []
  const impl = (async (input: string | URL | Request, init?: RequestInit) => {
    const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url
    calls.push({ url, init: init ?? {} })
    const next = script.shift()
    if (!next) throw new Error('no scripted answer left')
    return next(url, init ?? {})
  }) as typeof fetch
  return { fetch: impl, calls }
}

const mint = (cookie: string, status = 303): ((url: string) => Response) => () => new Response(null, { status, headers: { 'set-cookie': cookie + '; Path=/; HttpOnly', location: '/' } })

test('the token variant mints the cookie once, sets it on decorate, and re-mints after retried', async () => {
  const hub = fakeFetch([mint('dsh-auth=c1'), mint('dsh-auth=c2')])
  const auth = loopbackAuth.token({ token: async () => 'tok_live_abc123' }, 'http://127.0.0.1:3084/', hub.fetch)
  const headers: Record<string, string> = { accept: 'text/html', cookie: 'browser=1' }
  await auth.decorate(headers)
  assert.equal(headers.cookie, 'dsh-auth=c1', 'the browser cookie is replaced by the official one')
  assert.equal(hub.calls.length, 1)
  assert.equal(hub.calls[0]?.url, 'http://127.0.0.1:3084/?token=tok_live_abc123')
  assert.equal(hub.calls[0]?.init.redirect, 'manual', 'the 303 is not followed')
  assert.equal(hub.calls[0]?.init.method, 'GET')
  const second: Record<string, string> = {}
  await auth.decorate(second)
  assert.equal(hub.calls.length, 1, 'one mint serves every request')
  assert.equal(second.cookie, 'dsh-auth=c1')
  auth.retried = true
  await auth.decorate(second)
  assert.equal(hub.calls.length, 2, 'retried re-mints')
  assert.equal(second.cookie, 'dsh-auth=c2')
  assert.equal(auth.retried, false, 'the flag is consumed')
})

test('concurrent decorate calls share one mint', async () => {
  let release: (r: Response) => void = () => {}
  const gate = new Promise<Response>((resolve) => {
    release = resolve
  })
  let calls = 0
  const slow = (async () => {
    calls += 1
    return await gate
  }) as typeof fetch
  const auth = loopbackAuth.token({ token: async () => 'tok_x' }, 'http://127.0.0.1:1', slow)
  const all = Promise.all([auth.decorate({}), auth.decorate({}), auth.decorate({})])
  await new Promise((r) => setTimeout(r, 10))
  release(new Response(null, { status: 200, headers: { 'set-cookie': 'dsh-auth=one; Path=/' } }))
  await all
  assert.equal(calls, 1)
})

test('a mint without a cookie, a connection failure and a missing token are typed errors', async () => {
  const noCookie = loopbackAuth.token({ token: async () => 'tok_x' }, 'http://127.0.0.1:1', fakeFetch([() => new Response('nope', { status: 500 })]).fetch)
  await assert.rejects(noCookie.decorate({}), (error: { kind?: string; status?: number; message?: string }) => error.kind === 'no_cookie' && error.status === 500 && /500/.test(error.message ?? ''))
  const down = loopbackAuth.token({ token: async () => 'tok_x' }, 'http://127.0.0.1:1', fakeFetch([() => {
    throw new Error('ECONNREFUSED')
  }]).fetch)
  await assert.rejects(down.decorate({}), (error: { kind?: string }) => error.kind === 'connect')
  const noToken = loopbackAuth.token({ token: async () => {
    throw new Error('ENOENT: token file')
  } }, 'http://127.0.0.1:1', fakeFetch([]).fetch)
  await assert.rejects(noToken.decorate({}), (error: { kind?: string; message?: string }) => error.kind === 'token' && /token file/.test(error.message ?? ''))
})

test('the header variant always sets the header fresh and never forwards an inbound copy', async () => {
  const auth = loopbackAuth.header('X-Dsh-Auth', 'private-value-123456')
  const headers: Record<string, string> = { 'x-dsh-auth': 'inbound-copy-987654', accept: '*/*' }
  await auth.decorate(headers)
  assert.deepEqual(headers, { 'x-dsh-auth': 'private-value-123456', accept: '*/*' })
  auth.retried = true
  await auth.decorate(headers)
  assert.equal(auth.retried, false)
})

test('a stale answer is 401, 403, or a 303 to a login page', () => {
  assert.equal(isStaleAnswer(401, []), true)
  assert.equal(isStaleAnswer(403, []), true)
  assert.equal(isStaleAnswer(303, [['Location', '/login?next=/']]), true)
  assert.equal(isStaleAnswer(303, [['location', '/']]), false)
  assert.equal(isStaleAnswer(303, { location: '/LOGIN' }), true)
  assert.equal(isStaleAnswer(200, [['set-cookie', 'x=1']]), false)
})

test('the token and the cookie never survive the redactor', async () => {
  const auth = loopbackAuth.token({ token: async () => 'tok_secret_0123456789' }, 'http://127.0.0.1:1', fakeFetch([mint('dsh-auth=cookie-secret-value')]).fetch)
  await auth.decorate({})
  const line = sharedRedactor.text('mint failed for tok_secret_0123456789 with dsh-auth=cookie-secret-value; Path=/ (dsh-auth=cookie-secret-value)')
  assert.ok(!line.includes('tok_secret'), line)
  assert.ok(!line.includes('cookie-secret'), line)
  assert.equal(sharedRedactor.text('token=abcDEF-_123'), 'token=<redacted>')
})
