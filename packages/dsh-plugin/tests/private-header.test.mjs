// packages/dsh-plugin/tests/private-header.test.mjs
// The authentication provider of the gate's loopback requests: the owner Peer for the right
// private header only, from either carrier, one Peer for all of them.
import { test } from "node:test";
import assert from "node:assert/strict";
import { loadModule } from "./bundle.mjs";

const { createHeaderProvider, newHeaderSecret, headerValue, secretEquals } = await loadModule("src/host/private-header.ts");
const { GATE_HEADER } = await loadModule("src/shared/status.ts");

const makePeer = () => {
  const controller = new AbortController();
  return { controller, peer: { id: "peer-1", signal: controller.signal, principal: { kind: "owner" }, dispose: () => controller.abort() } };
};

test("the secret is 64 hex characters and fresh per call", () => {
  const a = newHeaderSecret();
  const b = newHeaderSecret();
  assert.match(a, /^[0-9a-f]{64}$/);
  assert.notEqual(a, b);
});

test("the provider answers the owner Peer for the right header only, from a Fetch Headers carrier", () => {
  const secret = newHeaderSecret();
  const made = [];
  const provider = createHeaderProvider({ secret, createPeer: () => { const p = makePeer(); made.push(p); return p.peer; } });
  assert.equal(provider.peer(), undefined);
  assert.equal(provider.authenticate({ headers: new Headers() }), undefined);
  assert.equal(provider.authenticate({ headers: new Headers({ [GATE_HEADER]: secret + "0" }) }), undefined);
  assert.equal(provider.authenticate({ headers: new Headers({ [GATE_HEADER]: "" }) }), undefined);
  assert.equal(provider.authenticate({ headers: new Headers({ "x-other": secret }) }), undefined);
  assert.equal(made.length, 0, "a wrong header mints nothing");
  const headers = new Headers({ [GATE_HEADER]: secret });
  const peer = provider.authenticate({ headers, method: "GET", url: "/" });
  assert.ok(peer, "the right header is answered");
  assert.equal(made.length, 1);
  assert.equal(peer, made[0].peer);
  assert.equal(peer.principal.kind, "owner");
  assert.equal(provider.authenticate({ headers }), peer, "the same Peer is handed out again");
  assert.equal(made.length, 1, "one Peer for all of the gate's requests");
  assert.equal(provider.peer(), peer);
});

test("the provider reads the node:http record too (lower-cased names, a repeated header joins)", () => {
  const secret = newHeaderSecret();
  const made = [];
  const provider = createHeaderProvider({ secret, createPeer: () => { const p = makePeer(); made.push(p.peer); return p.peer; } });
  assert.ok(provider.authenticate({ headers: { host: "127.0.0.1:3080", [GATE_HEADER]: secret } }));
  assert.ok(provider.authenticate({ headers: { "X-DSH-Remote-Computer-Gate": secret } }), "the case of the name does not matter");
  assert.equal(provider.authenticate({ headers: { [GATE_HEADER]: [secret, "x"] } }), undefined, "a repeated header is not the secret");
  assert.equal(provider.authenticate({ headers: { [GATE_HEADER]: ["x", secret] } }), undefined);
  assert.equal(made.length, 1, "one Peer serves both matches");
});

test("a disposed Peer is not handed out again: the next match mints a fresh one", () => {
  const secret = newHeaderSecret();
  const made = [];
  const provider = createHeaderProvider({ secret, createPeer: () => { const p = makePeer(); made.push(p); return p.peer; } });
  const headers = new Headers({ [GATE_HEADER]: secret });
  const first = provider.authenticate({ headers });
  made[0].controller.abort();
  const second = provider.authenticate({ headers });
  assert.notEqual(second, first);
  assert.equal(second.signal.aborted, false);
});

test("headerValue and secretEquals", () => {
  assert.equal(headerValue(new Headers({ "X-A": "1" }), "x-a"), "1");
  assert.equal(headerValue(new Headers(), "x-a"), undefined);
  assert.equal(headerValue({ "X-A": "1" }, "x-a"), "1");
  assert.equal(headerValue({ "a": ["1", "2"], "A": "3" }, "a"), "1, 2, 3");
  assert.equal(headerValue({ a: undefined }, "a"), undefined);
  assert.equal(secretEquals("abc", "abc"), true);
  assert.equal(secretEquals("abc", "abd"), false);
  assert.equal(secretEquals("ab", "abc"), false);
  assert.equal(secretEquals("", ""), true);
});
