// packages/dsh-plugin/tests/gate-service.test.mjs
// The gate's life in the Host, with the library replaced by a stub: what a start hands the
// library, the Hub pin (written after a join, refusing another Hub before any connection),
// the pending link's lifecycle, the names, the log lines, and the serialized restarts.
import { test, after } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, rmSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { hostname } from "node:os";
import { loadModule, recordingLogger, GATE_STUB } from "./bundle.mjs";

const { GateService, calls } = await loadModule("tests/doubles/service-entry.ts", { alias: GATE_STUB });
const dirs = [];
after(() => { for (const dir of dirs) rmSync(dir, { recursive: true, force: true }); });

const fresh = () => {
  calls.starts.length = 0;
  calls.handles.length = 0;
  calls.stops = 0;
  calls.leaves = 0;
  calls.leaveFails = false;
  calls.events = undefined;
  const { lines, logger } = recordingLogger();
  // A file store in memory with the same face as PluginFiles: the service reads and writes through it.
  const box = { pending: undefined, machine: {}, pin: undefined, left: 0 };
  const files = {
    dir: mkdtempSync(path.join(tmpdir(), "drc-plugin-gate-")),
    readPendingJoin: () => box.pending,
    readMachine: () => box.machine,
    readHubPin: () => box.pin,
    writePendingJoin: (v) => void (box.pending = v),
    clearPendingJoin: () => void (box.pending = undefined),
    updateMachine: (patch) => { for (const [k, v] of Object.entries(patch)) { if (typeof v === "string") box.machine = { ...box.machine, [k]: v }; else { const next = { ...box.machine }; delete next[k]; box.machine = next; } } return box.machine; },
    writeHubPin: (v) => void (box.pin = { ...box.pin, ...v, pinnedAt: box.pin?.hubWs === v.hubWs && box.pin.pinnedAt ? box.pin.pinnedAt : v.pinnedAt ?? 1 }),
    leave: () => { box.pending = undefined; box.pin = undefined; box.machine = {}; box.left += 1; },
  };
  const pending = { get: () => box.pending, set: (v) => void (box.pending = v) }, machine = { get: () => box.machine, set: (v) => void (box.machine = v) }, pin = { get: () => box.pin, set: (v) => void (box.pin = v) };
  const service = new GateService({ files, upstream: "http://127.0.0.1:3080", loopback: { retried: false, decorate: async () => {} }, log: logger });
  return { service, files, lines, pending, machine, pin, dir: files.dir };
};

test("a first start with a pasted link: the library gets the tunnel URL, the ticket, the device directory, the name and the loopback", async () => {
  const t = fresh();
  t.files.writePendingJoin({ ticket: "ticket_1-A", hubWs: "wss://hub.example/tunnel", savedAt: 1 });
  await t.service.configure({ hubUrl: "", machineName: "" });
  assert.equal(calls.starts.length, 1);
  const opts = calls.starts[0];
  assert.equal(opts.hub, "wss://hub.example/tunnel");
  assert.equal(opts.join, "ticket_1-A");
  assert.equal(opts.deviceKeyDir, t.dir);
  assert.equal(opts.name, hostname());
  assert.equal(opts.upstream, "http://127.0.0.1:3080");
  assert.equal(typeof opts.loopback.decorate, "function");
  const doc = t.service.status.snapshot();
  assert.equal(doc.state, "connecting");
  assert.equal(doc.hubUrl, "wss://hub.example/tunnel");
  assert.equal(doc.hubOrigin, "https://hub.example");
  assert.equal(doc.matchCode, undefined, "no code before the gate joined: it binds the device key the Hub received");
  assert.equal(doc.machineName, "");
});

test("joined: the pending link is spent, the pin and the Hub are written, the status says joined with the name and the code", async () => {
  const t = fresh();
  t.files.writePendingJoin({ ticket: "ticket_1-A", hubWs: "wss://hub.example/tunnel", savedAt: 1 });
  await t.service.configure({ hubUrl: "", machineName: "" });
  calls.events.joined({ machineId: "dsh-0123456789ab", name: hostname(), matchCode: "123456" });
  assert.equal(t.pending.get(), undefined, "the ticket is single-use");
  assert.deepEqual(t.pin.get(), { hubWs: "wss://hub.example/tunnel", origin: "https://hub.example", pinnedAt: t.pin.get().pinnedAt });
  assert.equal(t.machine.get().hub, "wss://hub.example/tunnel");
  let doc = t.service.status.snapshot();
  assert.equal(doc.state, "joined");
  assert.equal(doc.machineId, "dsh-0123456789ab");
  assert.equal(doc.matchCode, "123456");
  assert.equal(doc.grantExpiresAtMs, undefined, "a fresh join waits for the Hub's confirmation");
  assert.equal(doc.pinnedHubWs, "wss://hub.example/tunnel");
  assert.ok(t.lines.info.some((line) => /joined the Hub as .*waiting for the Hub to confirm the code/.test(line)));
  // The Hub's machine-confirmed frame: the grant's end, or null when it never ends.
  calls.events.confirmed({ grantExpiresAtMs: 1893456000000 });
  doc = t.service.status.snapshot();
  assert.equal(doc.state, "joined");
  assert.equal(doc.grantExpiresAtMs, 1893456000000);
  assert.equal(doc.matchCode, "123456", "the code stays on the page");
  calls.events.confirmed({ grantExpiresAtMs: null });
  assert.equal(t.service.status.snapshot().grantExpiresAtMs, null);
  assert.ok(t.lines.info.some((line) => /the Hub confirmed this machine/.test(line)));
  // A reconnect re-reports the join and then the confirmation: the wait shows again in between, honestly.
  calls.events.joined({ machineId: "dsh-0123456789ab", name: hostname(), matchCode: "123456" });
  assert.equal(t.service.status.snapshot().grantExpiresAtMs, undefined);
  calls.events.confirmed({ grantExpiresAtMs: null });
  assert.equal(t.service.status.snapshot().grantExpiresAtMs, null);
});

test("a restart with no link (the machine has its key) joins without a code: nothing waits, the Hub reports no confirmation", async () => {
  const t = fresh();
  t.pin.set({ hubWs: "wss://hub.example/tunnel", origin: "https://hub.example", pinnedAt: 1 });
  await t.service.configure({ hubUrl: "", machineName: "" });
  calls.events.joined({ machineId: "dsh-0123456789ab", name: hostname(), matchCode: "" });
  const doc = t.service.status.snapshot();
  assert.equal(doc.state, "joined");
  assert.equal(doc.matchCode, undefined);
  assert.equal(doc.grantExpiresAtMs, undefined);
});

test("leave tells the Hub through the gate before the files go: leave(), not stop(), then idle", async () => {
  const t = fresh();
  t.pin.set({ hubWs: "wss://hub.example/tunnel", origin: "https://hub.example", pinnedAt: 1 });
  await t.service.configure({ hubUrl: "", machineName: "" });
  calls.events.joined({ machineId: "dsh-0123456789ab", name: "Desk", matchCode: "123456" });
  calls.events.confirmed({ grantExpiresAtMs: null });
  await t.service.leave("wss://hub.example/tunnel");
  assert.equal(calls.leaves, 1, "the library's leave: machine-leave, then stopped");
  assert.equal(calls.stops, 0, "not a plain stop");
  assert.equal(calls.handles[0].state, "stopped");
  const doc = t.service.status.snapshot();
  assert.equal(doc.state, "idle");
  assert.equal(doc.hubUrl, "wss://hub.example/tunnel", "the configured address for the next start");
  assert.equal(doc.machineId, undefined);
  assert.equal(doc.matchCode, undefined);
  assert.equal(doc.grantExpiresAtMs, undefined);
  assert.equal(doc.pinnedHubWs, "wss://hub.example/tunnel", "the pin is the route's to delete, right after");
  assert.ok(t.lines.info.some((line) => /gate idle/.test(line)));
});

test("leave when the Hub does not answer: the gate falls back to a plain stop and the page still reaches idle", async () => {
  const t = fresh();
  t.pin.set({ hubWs: "wss://hub.example/tunnel", origin: "https://hub.example", pinnedAt: 1 });
  await t.service.configure({ hubUrl: "", machineName: "" });
  calls.leaveFails = true;
  try {
    await t.service.leave("");
  } finally {
    calls.leaveFails = false;
  }
  assert.equal(calls.leaves, 1);
  assert.equal(calls.stops, 1, "the fallback");
  assert.equal(t.service.status.snapshot().state, "idle");
  assert.ok(t.lines.info.some((line) => /gate leave failed: the Hub did not answer in 5 s; stopping instead/.test(line)));
});

test("a later start with another Hub is refused: hub-changed, the pin's reason, and no connection", async () => {
  const t = fresh();
  t.pin.set({ hubWs: "wss://hub.example/tunnel", origin: "https://hub.example", pinnedAt: 1 });
  t.pending.set({ ticket: "for-other-hub", hubWs: "wss://other.example/tunnel", savedAt: 1 });
  await t.service.configure({ hubUrl: "", machineName: "" });
  assert.equal(calls.starts.length, 0, "nothing connects");
  assert.equal(t.pending.get(), undefined, "a link for another Hub than the pinned one is spent, like the library's own refusal");
  const doc = t.service.status.snapshot();
  assert.equal(doc.state, "hub-changed");
  assert.equal(doc.hubUrl, "wss://other.example/tunnel");
  await t.service.configure({ hubUrl: "wss://other.example/tunnel", machineName: "" });
  assert.equal(calls.starts.length, 0, "nothing connects");
  assert.match(doc.detail, /other\.example\/tunnel/);
  assert.match(doc.detail, /hub\.example\/tunnel/);
  assert.equal(doc.hubUrl, "wss://other.example/tunnel");
  // The pinned Hub itself passes, with the configured address empty.
  await t.service.configure({ hubUrl: "", machineName: "" });
  assert.equal(calls.starts.length, 1);
  assert.equal(calls.starts[0].hub, "wss://hub.example/tunnel");
  assert.equal(calls.starts[0].join, undefined, "no link: the Rust gate flow");
});

test("a bare ticket with no Hub address is a bad link: the pending link is cleared and nothing starts", async () => {
  const t = fresh();
  t.files.writePendingJoin({ ticket: "abc", savedAt: 1 });
  await t.service.configure({ hubUrl: "", machineName: "" });
  assert.equal(calls.starts.length, 0);
  assert.equal(t.pending.get(), undefined);
  const doc = t.service.status.snapshot();
  assert.equal(doc.state, "bad-ticket");
  assert.match(doc.detail, /names no Hub/);
  assert.equal(doc.hubUrl, "");
});

test("a bad ticket or a changed Hub reported by the library clears the pending link and shows no code", async () => {
  const t = fresh();
  t.files.writePendingJoin({ ticket: "abc", hubWs: "wss://hub.example/tunnel", savedAt: 1 });
  await t.service.configure({ hubUrl: "", machineName: "" });
  assert.equal(t.service.status.snapshot().matchCode, undefined, "no code until the gate joined");
  calls.events.state("bad-ticket", "unknown ticket");
  assert.equal(t.pending.get(), undefined);
  const doc = t.service.status.snapshot();
  assert.equal(doc.state, "bad-ticket");
  assert.equal(doc.detail, "unknown ticket");
  assert.equal(doc.matchCode, undefined);
});

test("revoked by the library (the Hub removed the machine): the files go as on Leave, the code and the machine id are cleared, the reason is shown", async () => {
  const t = fresh();
  t.files.writePendingJoin({ ticket: "abc", hubWs: "wss://hub.example/tunnel", savedAt: 1 });
  await t.service.configure({ hubUrl: "", machineName: "" });
  calls.events.joined({ machineId: "dsh-0123456789ab", name: "Desk", matchCode: "123456" });
  assert.equal(t.pin.get()?.hubWs, "wss://hub.example/tunnel");
  calls.events.state("revoked", "the Hub removed this machine: machine_revoked (1008)");
  const doc = t.service.status.snapshot();
  assert.equal(doc.state, "revoked");
  assert.equal(doc.detail, "the Hub removed this machine: machine_revoked (1008)");
  assert.equal(doc.matchCode, undefined);
  assert.equal(doc.machineId, undefined);
  assert.equal(doc.pinnedHubWs, undefined, "the pin is gone");
  assert.equal(t.pin.get(), undefined);
  assert.equal(t.machine.get().hub, undefined, "the Hub goes with the pin");
  assert.ok(t.lines.info.some((line) => /gate revoked: the Hub removed this machine/.test(line)));
});

test("access-revoked notices are listed in the status, oldest first and at most 20, and Leave clears them", async () => {
  const t = fresh();
  t.pin.set({ hubWs: "wss://hub.example/tunnel", pinnedAt: 1 });
  await t.service.configure({ hubUrl: "", machineName: "" });
  calls.events.accessRevoked({ account: "42", name: "Ann" });
  const first = t.service.status.snapshot().revokedAccess;
  assert.equal(first.length, 1);
  assert.equal(first[0].account, "42");
  assert.equal(first[0].name, "Ann");
  assert.equal(typeof first[0].at, "number");
  assert.ok(t.lines.info.some((line) => line === 'the Hub removed the access of "Ann" (account 42) to this machine'));
  for (let i = 0; i < 25; i += 1) calls.events.accessRevoked({ account: String(100 + i), name: "N" + i });
  const kept = t.service.status.snapshot().revokedAccess;
  assert.equal(kept.length, 20);
  assert.equal(kept[0].account, "105", "the oldest go first");
  assert.equal(kept[19].account, "124");
  calls.events.state("joined");
  assert.equal(t.service.status.snapshot().revokedAccess.length, 20, "a state change keeps them");
  await t.service.leave("");
  assert.equal(t.service.status.snapshot().revokedAccess, undefined, "Leave clears them");
});

test("no Hub address at all: idle, not configured", async () => {
  const t = fresh();
  await t.service.configure({ hubUrl: "", machineName: "" });
  assert.equal(calls.starts.length, 0);
  assert.deepEqual(t.service.status.snapshot(), { state: "idle", hubUrl: "", name: hostname(), machineName: "" });
});

test("the names: the saved runtime name wins, else the configured default, else the host name", async () => {
  const t = fresh();
  t.pin.set({ hubWs: "wss://hub.example/tunnel", origin: "https://hub.example", pinnedAt: 1 });
  await t.service.configure({ hubUrl: "", machineName: "" });
  assert.equal(calls.starts[0].name, hostname());
  // The configured name is a default, used while no runtime name is saved.
  await t.service.configure({ hubUrl: "", machineName: "Configured" });
  assert.equal(calls.starts[1].name, "Configured");
  assert.equal(t.service.status.snapshot().machineName, "Configured");
  // A page rename (the saved runtime name) overrides the configured default.
  t.machine.set({ name: "Desk" });
  await t.service.configure({ hubUrl: "", machineName: "Configured" });
  assert.equal(calls.starts[2].name, "Desk");
  assert.equal(t.service.status.snapshot().name, "Desk");
});

test("a Hub address that names no Hub is idle with the reason; a library that throws starting is idle with its message", async () => {
  const t = fresh();
  await t.service.configure({ hubUrl: "hub.example", machineName: "" });
  assert.equal(calls.starts.length, 0);
  assert.equal(t.service.status.snapshot().state, "idle");
  assert.match(t.service.status.snapshot().detail, /not a ws:\/\//);
  t.files.writePendingJoin({ ticket: "t", hubWs: "wss://hub.example/tunnel", savedAt: 1 });
  const failing = new GateService({ files: t.files, upstream: "http://127.0.0.1:3080", loopback: { retried: false, decorate: async () => {} }, log: { info() {}, warn() {}, error() {}, debug() {} }, startGate: () => { throw new TypeError("options.upstream must be http://"); } });
  await failing.configure({ hubUrl: "", machineName: "" });
  assert.equal(failing.status.snapshot().state, "idle");
  assert.match(failing.status.snapshot().detail, /could not start: options\.upstream/);
});

test("a Hub on another machine without TLS is idle with the reason and never dialled; a loopback Hub keeps ws://", async () => {
  const t = fresh();
  for (const hubUrl of ["ws://hub.example/tunnel", "http://192.168.1.20:50590"]) {
    await t.service.configure({ hubUrl, machineName: "" });
    assert.equal(calls.starts.length, 0, hubUrl);
    assert.equal(t.service.status.snapshot().state, "idle");
    assert.match(t.service.status.snapshot().detail, /is reached over TLS only/);
  }
  t.files.writePendingJoin({ ticket: "t", hubWs: "ws://hub.example", savedAt: 1 });
  await t.service.configure({ hubUrl: "", machineName: "" });
  assert.equal(calls.starts.length, 0, "a link saved before the rule is not dialled either");
  t.files.clearPendingJoin();
  await t.service.configure({ hubUrl: "ws://127.0.0.1:50590", machineName: "" });
  assert.equal(calls.starts.length, 1);
  assert.equal(calls.starts[0].hub, "ws://127.0.0.1:50590/tunnel");
});

test("restarts are serialized: the previous gate is stopped before the next starts, and stop is awaited", async () => {
  const t = fresh();
  t.pin.set({ hubWs: "wss://hub.example/tunnel", origin: "https://hub.example", pinnedAt: 1 });
  const one = t.service.configure({ hubUrl: "", machineName: "" });
  const two = t.service.configure({ hubUrl: "", machineName: "Two" });
  await Promise.all([one, two]);
  assert.equal(calls.starts.length, 2);
  assert.equal(calls.stops, 1, "the first handle was stopped before the second start");
  assert.equal(calls.starts[1].name, "Two");
  await t.service.stop("idle", "wss://hub.example/tunnel");
  assert.equal(calls.stops, 2);
  const doc = t.service.status.snapshot();
  assert.equal(doc.state, "idle");
  assert.equal(doc.hubUrl, "wss://hub.example/tunnel", "the next start's address is kept for the page");
  assert.equal(doc.pinnedHubWs, "wss://hub.example/tunnel", "the files stay until Leave");
});

test("log lines never carry the header secret; one line per state change", async () => {
  const t = fresh();
  const secret = "a" + "b".repeat(63);
  t.service.hide(secret);
  t.pin.set({ hubWs: "wss://hub.example/tunnel", origin: "https://hub.example", pinnedAt: 1 });
  await t.service.configure({ hubUrl: "", machineName: "" });
  calls.events.state("offline", "the Hub closed the link (" + secret + ")");
  calls.events.log("loopback request carried " + secret);
  const joined = t.lines.info.filter((line) => /gate (connecting|offline)/.test(line));
  assert.equal(joined.length, 2);
  for (const line of t.lines.info) assert.equal(line.includes(secret), false, line);
  assert.ok(t.lines.info.some((line) => line.includes("<redacted>")));
});
