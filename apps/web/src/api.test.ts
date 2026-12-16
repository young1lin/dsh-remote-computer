import assert from 'node:assert/strict';
import test from 'node:test';
import { ApiError } from './api-error.ts';
import { api } from './api.ts';

type Sent = { url: string; init: RequestInit };

/** The one request `api` makes for `call`, answered with `status` and `body`; nothing is sent. */
async function sent(call: () => Promise<unknown>, status = 204, body = ''): Promise<Sent> {
  const real = globalThis.fetch;
  const calls: Sent[] = [];
  globalThis.fetch = ((input: string | URL | Request, init?: RequestInit) => {
    calls.push({ url: String(input), init: init ?? {} });
    return Promise.resolve(new Response(status === 204 ? null : body, { status }));
  }) as typeof fetch;
  try {
    await call();
  } finally {
    globalThis.fetch = real;
  }
  assert.equal(calls.length, 1, 'one request');
  return calls[0];
}

const header = (init: RequestInit, name: string): string | undefined => (init.headers as Record<string, string>)[name];

// 2026-12-06: the first build of the removal called the list's path with no id in it, and only reading the bundle
// showed it. The request is asserted here, where the build cannot hide it.
test('a passkey is removed by its own id: DELETE /api/v0/passkeys/{id}, with the header a form cannot send', async () => {
  const { url, init } = await sent(() => api.passkeyRemove(7));
  assert.equal(url, '/api/v0/passkeys/7');
  assert.equal(init.method, 'DELETE');
  assert.equal(init.body, undefined);
  assert.equal(header(init, 'x-drc'), '1');
  assert.equal(init.credentials, 'same-origin');
});

// 2026-12-16: the Sessions card. The list is a GET; the end names the session by the hex of its token hash in
// its own path, and sends the header a form cannot send.
test('the sessions are listed, and another one is ended by its own id: DELETE /api/v0/account/sessions/{id}', async () => {
  const id = 'ab'.repeat(32);
  const list = await sent(() => api.sessions(), 200, JSON.stringify({ current: id, sessions: [{ id, client: null, signInIp: '192.0.2.1', lastIp: '192.0.2.2', createdAtMs: 1, lastSeenAtMs: 2, expiresAtMs: 3, revokedAtMs: null, trustedUntilMs: null }] }));
  assert.equal(list.url, '/api/v0/account/sessions');
  assert.equal(list.init.method, 'GET');
  assert.equal(header(list.init, 'x-drc'), undefined);
  const ended = await sent(() => api.sessionEnd(id));
  assert.equal(ended.url, '/api/v0/account/sessions/' + id);
  assert.equal(ended.init.method, 'DELETE');
  assert.equal(ended.init.body, undefined);
  assert.equal(header(ended.init, 'x-drc'), '1');
  // Later the same day: the one button for the rest of them is the same path with no id in it.
  const others = await sent(() => api.sessionsEndOthers(), 200, JSON.stringify({ ended: 2 }));
  assert.equal(others.url, '/api/v0/account/sessions');
  assert.equal(others.init.method, 'DELETE');
  assert.equal(others.init.body, undefined);
  assert.equal(header(others.init, 'x-drc'), '1');
});

test('a GET carries no such header and no body; a POST carries the header, and a JSON body with it', async () => {
  const read = await sent(() => api.passkeys(), 200, '{"passkeys":[]}');
  assert.equal(read.url, '/api/v0/passkeys');
  assert.equal(read.init.method, 'GET');
  assert.equal(header(read.init, 'x-drc'), undefined);
  const off = await sent(() => api.totpDisable());
  assert.equal(off.url, '/api/v0/totp/disable');
  assert.equal(header(off.init, 'x-drc'), '1');
  const signIn = await sent(() => api.login('lead', 'a-password-2026', false, '123456'));
  assert.equal(signIn.url, '/api/v0/login');
  assert.equal(header(signIn.init, 'x-drc'), '1');
  assert.equal(header(signIn.init, 'content-type'), 'application/json');
  assert.equal(signIn.init.body, JSON.stringify({ account: 'lead', password: 'a-password-2026', keepSignedIn: false, client: 'web', totp: '123456' }));
});

test("the Hub's refusal keeps its status, its code, its words and its retry hint", async () => {
  const refused = async (status: number, body: string): Promise<unknown> => sent(() => api.passkeyRemove(9), status, body).catch((error: unknown) => error);
  const last = (await refused(409, '{"error":"passkey_last","message":"This is the last way to sign in"}')) as ApiError;
  assert.ok(last instanceof ApiError);
  assert.deepEqual([last.status, last.code, last.message, last.retryAfterMs], [409, 'passkey_last', 'This is the last way to sign in', null]);
  const limited = (await refused(429, '{"error":"rate_limited","message":"Slow down","retryAfterMs":9000}')) as ApiError;
  assert.deepEqual([limited.code, limited.retryAfterMs], ['rate_limited', 9000]);
  const plain = (await refused(502, '<html>bad gateway</html>')) as ApiError;
  assert.deepEqual([plain.status, plain.code, plain.message], [502, 'http_error', '502']);
});
