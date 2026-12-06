// packages/dsh-plugin/tests/status-cache.test.mjs
// The status the page keeps for the next opening of the Remote Computer page
// (client/status-cache.ts): the read at load, what the panel remembers, the unload, and the poll's
// cadence for each state.
import { test } from "node:test";
import assert from "node:assert/strict";
import { loadModule } from "./bundle.mjs";

const joined = { state: "joined", hubUrl: "wss://hub.example/tunnel", machineName: "", grantExpiresAtMs: 1 };
const connecting = { state: "connecting", hubUrl: "wss://hub.example/tunnel", machineName: "" };

/** A read the test resolves or rejects when it chooses. */
function deferredRead() {
  let resolve, reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { read: () => promise, resolve, reject, promise };
}

const settle = () => new Promise((resolve) => setImmediate(resolve));

test("nothing is known before a read, and the read at load is kept for the first opening", async () => {
  const cache = await loadModule("src/client/status-cache.ts");
  assert.equal(cache.knownStatus(), undefined);
  const pending = deferredRead();
  const forget = cache.seedStatus(pending.read);
  assert.equal(cache.knownStatus(), undefined);
  pending.resolve(joined);
  await settle();
  assert.deepEqual(cache.knownStatus(), joined);
  forget();
  assert.equal(cache.knownStatus(), undefined);
});

test("what the panel showed wins over a read at load that answers later", async () => {
  const cache = await loadModule("src/client/status-cache.ts");
  const pending = deferredRead();
  const forget = cache.seedStatus(pending.read);
  cache.rememberStatus(joined);
  pending.resolve(connecting);
  await settle();
  assert.deepEqual(cache.knownStatus(), joined);
  cache.rememberStatus(connecting);
  assert.deepEqual(cache.knownStatus(), connecting);
  forget();
});

test("a failed read at load leaves nothing behind, and unloading ignores a read still under way", async () => {
  const cache = await loadModule("src/client/status-cache.ts");
  const failing = deferredRead();
  const forgetFailed = cache.seedStatus(failing.read);
  failing.reject(new Error("the Host did not answer"));
  await settle();
  assert.equal(cache.knownStatus(), undefined);
  forgetFailed();

  const late = deferredRead();
  const forget = cache.seedStatus(late.read);
  forget();
  late.resolve(joined);
  await settle();
  assert.equal(cache.knownStatus(), undefined);
});

test("the poll waits 15 s once joined and 3 s while joining or waiting for the code's confirmation", async () => {
  const { pollDelay, POLL_MS } = await loadModule("src/client/status-cache.ts");
  assert.equal(pollDelay(joined), POLL_MS.joined);
  assert.equal(pollDelay(connecting), POLL_MS.joining);
  assert.equal(pollDelay(undefined), POLL_MS.joining);
  assert.equal(pollDelay({ ...joined, matchCode: "123456", grantExpiresAtMs: undefined }), POLL_MS.confirming);
  assert.deepEqual({ ...POLL_MS }, { joining: 3000, confirming: 3000, joined: 15000 });
});
