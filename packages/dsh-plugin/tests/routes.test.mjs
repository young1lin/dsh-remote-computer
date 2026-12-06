// packages/dsh-plugin/tests/routes.test.mjs
// The four routes on a fake web server: the page's marker and the Origin check in front,
// GET status, POST join (parseJoin through the real gate library; the ticket never echoed; the
// Hub named for confirmation first, a link for another Hub than the configured one refused),
// POST name, POST leave, the body limits, and the disposer.
import { test, after } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, rmSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { loadModule, recordingLogger } from "./bundle.mjs";

const { mountRoutes, sameOriginCall, StatusModel, PluginFiles } = await loadModule("tests/doubles/routes-entry.ts");
const { STATUS_PATH, JOIN_PATH, NAME_PATH, LEAVE_PATH, CLIENT_HEADER } = await loadModule("src/shared/status.ts");
const LINK = "https://hub.example/add#ticket=ticket_1-A&room=Home&hub=key-7"; // an earlier release's link: its room is not kept
const dirs = [];
after(() => { for (const dir of dirs) rmSync(dir, { recursive: true, force: true }); });

function fakeWeb() {
  const routes = new Map();
  return { routes, register(route) { routes.set(route.path, route); return () => routes.delete(route.path); } };
}

/** One request through a registered route: the handler attaches its body listeners, then the body is emitted. */
function call(web, method, pathname, headers = {}, body) {
  return new Promise((resolve) => {
    const route = web.routes.get(pathname);
    if (!route) return resolve({ status: 404 });
    const emits = [];
    const req = { method, headers, url: pathname, on(event, cb) { if (event === "data" && body !== undefined) emits.push(() => cb(Buffer.from(body))); if (event === "end") emits.push(() => cb()); } };
    const res = { statusCode: 200, head: {}, payload: "", writeHead(status, head) { this.statusCode = status; this.head = head ?? {}; }, end(text) { this.payload = text ?? ""; resolve({ status: this.statusCode, head: this.head, json: this.payload ? JSON.parse(this.payload) : undefined }); } };
    route.handler(req, res, { principal: { kind: "owner" } });
    queueMicrotask(() => { for (const emit of emits) emit(); });
  });
}

function harness(config = {}) {
  const dir = mkdtempSync(path.join(tmpdir(), "drc-plugin-routes-"));
  dirs.push(dir);
  const web = fakeWeb();
  const { lines, logger } = recordingLogger();
  const status = new StatusModel({ state: "idle", hubUrl: "", machineName: "" });
  const gate = { configured: [], stops: [], leaves: [], status, async configure(cfg) { gate.configured.push(cfg); status.set({ state: "connecting" }); }, async stop(state, hub) { gate.stops.push([state, hub]); status.set({ state, hubUrl: hub }); }, async leave(hub) { gate.leaves.push(hub); status.set({ state: "idle", hubUrl: hub, matchCode: undefined, machineId: undefined }); } };
  const files = new PluginFiles(dir);
  const dispose = mountRoutes({ web, status, gate, files, config: { hubUrl: "", machineName: "Desk-config", ...config }, log: logger });
  return { dir, web, lines, status, gate, files, dispose, marker: { host: "127.0.0.1:3080", [CLIENT_HEADER]: "1" } };
}

test("the four routes are mounted as exact, auth-required routes, and the disposer unmounts them", () => {
  const h = harness();
  assert.deepEqual([...h.web.routes.keys()].sort(), [STATUS_PATH, JOIN_PATH, NAME_PATH, LEAVE_PATH].sort());
  for (const route of h.web.routes.values()) assert.equal(route.kind, "exact");
  assert.equal(h.web.routes.get(STATUS_PATH).auth, "required");
  h.dispose();
  assert.equal(h.web.routes.size, 0);
  assert.ok(h.lines.info.some((line) => /routes mounted under \/api\/dsh-remote-computer/.test(line)));
});

test("GET status needs the page's marker and answers the document", async () => {
  const h = harness();
  h.status.set({ state: "joined", name: "Desk", hubUrl: "wss://hub.example/tunnel", machineName: "Desk-config" });
  const refused = await call(h.web, "GET", STATUS_PATH, { host: "127.0.0.1:3080" });
  assert.equal(refused.status, 403);
  assert.deepEqual(refused.json, { error: "forbidden" });
  const ok = await call(h.web, "GET", STATUS_PATH, h.marker);
  assert.equal(ok.status, 200);
  assert.equal(ok.head["cache-control"], "no-store");
  assert.match(ok.head["content-type"], /application\/json/);
  assert.deepEqual(ok.json, { state: "joined", name: "Desk", hubUrl: "wss://hub.example/tunnel", machineName: "Desk-config" });
  assert.equal(await call(h.web, "POST", STATUS_PATH, h.marker, "{}").then((r) => r.status), 405);
  h.dispose();
});

test("a browser Origin must be this server's own http or https authority; no Origin (same-origin GET, the gate's loopback) passes", () => {
  assert.equal(sameOriginCall({ host: "127.0.0.1:3080", [CLIENT_HEADER]: "1" }), true);
  assert.equal(sameOriginCall({ host: "127.0.0.1:3080", origin: "http://127.0.0.1:3080", [CLIENT_HEADER]: "1" }), true);
  assert.equal(sameOriginCall({ host: "hub.example", origin: "https://hub.example", [CLIENT_HEADER]: "1" }), true);
  assert.equal(sameOriginCall({ host: "127.0.0.1:3080", origin: "http://evil.example", [CLIENT_HEADER]: "1" }), false);
  assert.equal(sameOriginCall({ host: "127.0.0.1:3080", origin: "null", [CLIENT_HEADER]: "1" }), false);
  assert.equal(sameOriginCall({ host: "127.0.0.1:3080", origin: "https://127.0.0.1:3080", [CLIENT_HEADER]: "1" }), true, "either scheme on the same authority, like the Host's own fence: the listener may sit behind a TLS proxy");
  assert.equal(sameOriginCall({ origin: "http://127.0.0.1:3080", [CLIENT_HEADER]: "1" }), false, "no Host, no comparison");
  assert.equal(sameOriginCall({ host: "127.0.0.1:3080", [CLIENT_HEADER]: "0" }), false);
  assert.equal(sameOriginCall({ host: "127.0.0.1:3080" }), false);
});

test("POST join: garbage is 400 with the library's reason; a link is 409 naming its Hub until hubOrigin confirms it, then saves the pending join, restarts the gate and never echoes the ticket", async () => {
  const h = harness();
  const bad = await call(h.web, "POST", JOIN_PATH, h.marker, JSON.stringify({ link: "not a link" }));
  assert.equal(bad.status, 400);
  assert.match(bad.json.error, /not a join link/);
  const empty = await call(h.web, "POST", JOIN_PATH, h.marker, JSON.stringify({ link: "  " }));
  assert.equal(empty.status, 400);
  const missing = await call(h.web, "POST", JOIN_PATH, h.marker, JSON.stringify({}));
  assert.equal(missing.status, 400);
  assert.equal(h.gate.configured.length, 0);
  // The Hub is named first: nothing is saved and nothing restarts until the page sends its origin back.
  const ask = await call(h.web, "POST", JOIN_PATH, h.marker, JSON.stringify({ link: "  " + LINK + "\n" }));
  assert.equal(ask.status, 409);
  assert.equal(ask.json.confirmHub, "https://hub.example");
  assert.match(ask.json.error, /confirm the Hub at https:\/\/hub\.example .*full control of this DSH/);
  const wrong = await call(h.web, "POST", JOIN_PATH, h.marker, JSON.stringify({ link: LINK, hubOrigin: "https://evil.example" }));
  assert.equal(wrong.status, 409, "another origin is not a confirmation of this one");
  assert.equal(wrong.json.confirmHub, "https://hub.example");
  assert.equal(existsSync(path.join(h.dir, "pending-join.json")), false);
  assert.equal(h.gate.configured.length, 0);
  for (const answer of [ask, wrong]) assert.equal(JSON.stringify(answer.json).includes("ticket_1-A"), false);
  const ok = await call(h.web, "POST", JOIN_PATH, h.marker, JSON.stringify({ link: "  " + LINK + "\n", hubOrigin: "https://hub.example" }));
  assert.equal(ok.status, 200);
  assert.equal(ok.json.state, "connecting");
  assert.equal(JSON.stringify(ok.json).includes("ticket_1-A"), false, "the ticket is not in the answer");
  const pending = JSON.parse(readFileSync(path.join(h.dir, "pending-join.json"), "utf8"));
  assert.equal(pending.ticket, "ticket_1-A");
  assert.equal(pending.room, undefined, "the link's room is not kept: the Hub has no Rooms");
  assert.equal(typeof pending.savedAt, "number");
  assert.deepEqual(h.gate.configured, [{ hubUrl: "", machineName: "Desk-config" }]);
  for (const line of h.lines.info) assert.equal(line.includes("ticket_1-A"), false, "the ticket is not in the log either: " + line);
  assert.ok(h.lines.info.some((line) => /join link saved/.test(line)));
  h.dispose();
});

test("POST join with a configured Hub: a link for another Hub is 400 and saves nothing; a bare ticket confirms the configured Hub; with no Hub known it is saved for the gate to refuse", async () => {
  const h = harness({ hubUrl: "wss://home.example/tunnel" });
  const other = await call(h.web, "POST", JOIN_PATH, h.marker, JSON.stringify({ link: LINK, hubOrigin: "https://hub.example" }));
  assert.equal(other.status, 400);
  assert.match(other.json.error, /this link is for the Hub at https:\/\/hub\.example, but this machine is set to the Hub at https:\/\/home\.example/);
  assert.equal(other.json.confirmHub, undefined);
  const same = await call(h.web, "POST", JOIN_PATH, h.marker, JSON.stringify({ link: "https://home.example/add#ticket=t-home" }));
  assert.equal(same.status, 409, "the configured Hub's own link is still named first");
  assert.equal(same.json.confirmHub, "https://home.example");
  const bare = await call(h.web, "POST", JOIN_PATH, h.marker, JSON.stringify({ link: "ticket-bare-1" }));
  assert.equal(bare.status, 409);
  assert.equal(bare.json.confirmHub, "https://home.example", "a bare ticket goes to the configured Hub, so that one is named");
  assert.equal(existsSync(path.join(h.dir, "pending-join.json")), false);
  const ok = await call(h.web, "POST", JOIN_PATH, h.marker, JSON.stringify({ link: "ticket-bare-1", hubOrigin: "https://home.example" }));
  assert.equal(ok.status, 200);
  assert.equal(JSON.parse(readFileSync(path.join(h.dir, "pending-join.json"), "utf8")).ticket, "ticket-bare-1");
  h.dispose();
  const none = harness();
  const plain = await call(none.web, "POST", JOIN_PATH, none.marker, JSON.stringify({ link: "http://hub.example/add#ticket=ticket_plain_1", hubOrigin: "http://hub.example" }));
  assert.equal(plain.status, 400, "a Hub on another machine over http is refused before anything is saved");
  assert.match(plain.json.error, /the Hub at hub\.example over http:\/\/: a Hub on another machine is reached over TLS only/);
  assert.ok(!JSON.stringify(plain.json).includes("ticket_plain_1"), "the refusal never echoes the ticket");
  assert.equal(existsSync(path.join(none.dir, "pending-join.json")), false);
  const unknown = await call(none.web, "POST", JOIN_PATH, none.marker, JSON.stringify({ link: "ticket-bare-2" }));
  assert.equal(unknown.status, 200, "no Hub to name: saved, and the gate service answers bad-ticket (the link names no Hub)");
  assert.deepEqual(none.gate.configured.length, 1);
  none.dispose();
});

test("POST name: a bad name is 400; a good one lands in machine.json (merged) and is re-announced", async () => {
  const h = harness();
  writeFileSync(path.join(h.dir, "machine.json"), JSON.stringify({ room: "Home" })); // an earlier release's key, kept by the merge
  const bad = await call(h.web, "POST", NAME_PATH, h.marker, JSON.stringify({ name: "x".repeat(61) }));
  assert.equal(bad.status, 400);
  const notString = await call(h.web, "POST", NAME_PATH, h.marker, JSON.stringify({ name: 7 }));
  assert.equal(notString.status, 400);
  assert.match(notString.json.error, /1-60 characters/, "the route's own reason, not the body reader's");
  const ok = await call(h.web, "POST", NAME_PATH, h.marker, JSON.stringify({ name: "  Desk  " }));
  assert.equal(ok.status, 200);
  assert.deepEqual(JSON.parse(readFileSync(path.join(h.dir, "machine.json"), "utf8")), { room: "Home", name: "Desk" });
  assert.deepEqual(h.gate.configured, [{ hubUrl: "", machineName: "Desk-config" }]);
  h.dispose();
});

test("POST leave: the Hub is told through the gate (leave, with the configured Hub address), then the device key, the pin and the pending link go", async () => {
  const h = harness();
  h.files.writePendingJoin({ ticket: "t", savedAt: 1 });
  h.files.writeHubPin({ hubWs: "wss://hub.example/tunnel", origin: "https://hub.example" });
  writeFileSync(path.join(h.dir, "machine.json"), JSON.stringify({ name: "Desk", room: "Home", hub: "wss://hub.example/tunnel" }));
  h.status.set({ state: "joined", machineId: "dsh-0123456789ab", matchCode: "123456", pinnedHubWs: "wss://hub.example/tunnel" });
  const ok = await call(h.web, "POST", LEAVE_PATH, h.marker, "{}");
  assert.equal(ok.status, 200);
  assert.deepEqual(h.gate.leaves, [""], "gate.leave(config.hubUrl); a plain stop is not enough: the Hub must forget the machine");
  assert.deepEqual(h.gate.stops, []);
  assert.equal(ok.json.state, "idle");
  assert.equal(ok.json.matchCode, undefined);
  assert.equal(ok.json.pinnedHubWs, undefined);
  assert.equal(existsSync(path.join(h.dir, "pending-join.json")), false);
  assert.equal(existsSync(path.join(h.dir, "hub-pin.json")), false);
  assert.deepEqual(JSON.parse(readFileSync(path.join(h.dir, "machine.json"), "utf8")), { name: "Desk" });
  assert.ok(h.lines.info.some((line) => /left the Hub/.test(line)));
  h.dispose();
});

test("an oversized or malformed body is refused; a route failure is a 500", async () => {
  const h = harness();
  const big = await call(h.web, "POST", JOIN_PATH, h.marker, JSON.stringify({ link: "x".repeat(9000) }));
  assert.equal(big.status, 413);
  const broken = await call(h.web, "POST", JOIN_PATH, h.marker, "{not json");
  assert.equal(broken.status, 400);
  h.gate.configure = async () => { throw new Error("boom"); };
  const failed = await call(h.web, "POST", JOIN_PATH, h.marker, JSON.stringify({ link: LINK, hubOrigin: "https://hub.example" }));
  assert.equal(failed.status, 500);
  assert.equal(failed.json.error, "boom");
  assert.ok(h.lines.error.some((line) => /route failed: boom/.test(line)));
  assert.equal(JSON.stringify(failed.json).includes("ticket_1-A"), false);
  h.dispose();
});
