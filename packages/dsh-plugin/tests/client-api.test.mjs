// packages/dsh-plugin/tests/client-api.test.mjs
// The page's two calls to the Host: the marker header on every request, the JSON body, the
// error message of a refusal, the join's request to confirm the Hub, and the shape check of an answer.
import { test } from "node:test";
import assert from "node:assert/strict";
import { loadModule } from "./bundle.mjs";

const { fetchStatus, postAction, routeUrl, isStatusDocument, HubConfirmation } = await loadModule("src/client/api.ts");
const { STATUS_PATH, JOIN_PATH, NAME_PATH, LEAVE_PATH, CLIENT_HEADER } = await loadModule("src/shared/status.ts");

function stubFetch(answer) {
  const calls = [];
  const fetchImpl = async (url, init) => {
    calls.push({ url, init });
    const next = typeof answer === "function" ? answer(calls.length) : answer;
    return new Response(JSON.stringify(next.body), { status: next.status ?? 200 });
  };
  return { calls, fetchImpl };
}
const doc = { state: "connecting", hubUrl: "wss://hub.example/tunnel", machineName: "" };

test("routeUrl: the routes count from the page's base, so the page works where a Hub relays it", async () => {
  // Through a Hub the DSH page lives at /m/<machine-id>/ on the Hub's origin: a path from the
  // root would be the Hub's own route and answer 404 (the owner met it on 2026-12-04).
  assert.equal(routeUrl(STATUS_PATH, "http://localhost:50590/m/dsh-0123456789ab/"), "http://localhost:50590/m/dsh-0123456789ab/api/dsh-remote-computer/status");
  assert.equal(routeUrl(JOIN_PATH, "https://hub.example/m/dsh-0123456789ab/"), "https://hub.example/m/dsh-0123456789ab/api/dsh-remote-computer/join");
  assert.equal(routeUrl(STATUS_PATH, "http://127.0.0.1:3080/"), "http://127.0.0.1:3080" + STATUS_PATH, "served from the root: the same request as before");
  assert.equal(routeUrl(STATUS_PATH), STATUS_PATH, "no document, no base: the path is the URL");
  const { calls, fetchImpl } = stubFetch({ body: doc });
  await fetchStatus(fetchImpl);
  assert.equal(calls[0].url, STATUS_PATH);
});

test("fetchStatus: GET the status path with the marker, no-store; the document comes back", async () => {
  const { calls, fetchImpl } = stubFetch({ body: doc });
  assert.deepEqual(await fetchStatus(fetchImpl), doc);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, STATUS_PATH);
  assert.equal(calls[0].init.headers[CLIENT_HEADER], "1");
  assert.equal(calls[0].init.cache, "no-store");
  assert.equal(calls[0].init.method, undefined, "a plain GET");
});

test("postAction: POST JSON with the marker to the action path; the new status comes back", async () => {
  const { calls, fetchImpl } = stubFetch({ body: { ...doc, state: "joined", name: "Desk" } });
  const joined = await postAction(JOIN_PATH, { link: "abc" }, fetchImpl);
  assert.equal(joined.state, "joined");
  await postAction(NAME_PATH, { name: "Desk" }, fetchImpl);
  await postAction(LEAVE_PATH, {}, fetchImpl);
  assert.deepEqual(calls.map((c) => c.url), [JOIN_PATH, NAME_PATH, LEAVE_PATH]);
  for (const c of calls) {
    assert.equal(c.init.method, "POST");
    assert.equal(c.init.headers["content-type"], "application/json");
    assert.equal(c.init.headers[CLIENT_HEADER], "1");
    assert.equal(typeof c.init.body, "string");
  }
  assert.deepEqual(JSON.parse(calls[0].init.body), { link: "abc" });
});

test("a refusal's reason is the Error's message; without one, the status is named", async () => {
  const { fetchImpl } = stubFetch({ status: 400, body: { error: "not a join link or a ticket: no ticket= in it, and it is not a single code" } });
  await assert.rejects(postAction(JOIN_PATH, { link: "zzz" }, fetchImpl), /not a join link or a ticket/);
  const bare = stubFetch({ status: 403, body: { error: "forbidden" } });
  await assert.rejects(postAction(LEAVE_PATH, {}, bare.fetchImpl), /forbidden/);
  const noBody = stubFetch({ status: 500, body: {} });
  await assert.rejects(fetchStatus(noBody.fetchImpl), /the status could not be read \(HTTP 500\)/);
  const notJson = { fetchImpl: async () => new Response("nope", { status: 502 }) };
  await assert.rejects(fetchStatus(notJson.fetchImpl), /HTTP 502/);
});

test("the join's 409 with confirmHub is a HubConfirmation carrying the origin; a 409 without it is a plain refusal", async () => {
  const ask = stubFetch({ status: 409, body: { error: "confirm the Hub at https://hub.example before joining it", confirmHub: "https://hub.example" } });
  const error = await postAction(JOIN_PATH, { link: "abc" }, ask.fetchImpl).catch((e) => e);
  assert.ok(error instanceof HubConfirmation);
  assert.equal(error.hubOrigin, "https://hub.example");
  assert.match(error.message, /confirm the Hub/);
  const plain = stubFetch({ status: 409, body: { error: "conflict" } });
  const other = await postAction(JOIN_PATH, { link: "abc" }, plain.fetchImpl).catch((e) => e);
  assert.equal(other instanceof HubConfirmation, false);
  assert.equal(other.message, "conflict");
  const badRequest = stubFetch({ status: 400, body: { error: "no", confirmHub: "https://hub.example" } });
  assert.equal((await postAction(JOIN_PATH, { link: "abc" }, badRequest.fetchImpl).catch((e) => e)) instanceof HubConfirmation, false, "only a 409 asks");
});

test("the access-revoked notices are part of a readable status only when well formed", () => {
  assert.equal(isStatusDocument({ ...doc, state: "revoked", revokedAccess: [{ account: "42", name: "Ann", at: 1 }] }), true);
  for (const revokedAccess of [{}, [{ account: 42, name: "Ann", at: 1 }], [{ account: "42", at: 1 }], [{ account: "42", name: "Ann", at: "now" }], [null]]) {
    assert.equal(isStatusDocument({ ...doc, revokedAccess }), false, JSON.stringify(revokedAccess));
  }
});

test("an answer that is not a status document is refused", async () => {
  for (const body of [{}, { state: "nope", hubUrl: "", machineName: "" }, { state: "idle", hubUrl: 7, machineName: "" }, { ...doc, grantExpiresAtMs: "never" }, null, "x"]) {
    assert.equal(isStatusDocument(body), false, JSON.stringify(body));
    const { fetchImpl } = stubFetch({ body });
    await assert.rejects(fetchStatus(fetchImpl), /cannot read/);
  }
  assert.equal(isStatusDocument(doc), true);
  assert.equal(isStatusDocument({ ...doc, state: "no-web-server" }), true);
  assert.equal(isStatusDocument({ ...doc, grantExpiresAtMs: 1893456000000 }), true, "the grant's end");
  assert.equal(isStatusDocument({ ...doc, grantExpiresAtMs: null }), true, "never expires");
});
