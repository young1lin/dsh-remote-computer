// packages/dsh-plugin/tests/state-files.test.mjs
// The plugin's files next to the device key: the pending-join lifecycle (write, read, clear),
// machine.json shared with the gate library (merge, never replace), the Hub pin, and leave.
import { test, after } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { loadModule } from "./bundle.mjs";

const { PluginFiles, DEVICE_KEY_FILE, HUB_PIN_FILE, PENDING_JOIN_FILE, MACHINE_FILE } = await loadModule("src/host/state-files.ts");

const dirs = [];
after(() => { for (const dir of dirs) rmSync(dir, { recursive: true, force: true }); });
const fresh = () => { const dir = mkdtempSync(path.join(tmpdir(), "drc-plugin-files-")); dirs.push(dir); return new PluginFiles(dir); };
const read = (files, name) => JSON.parse(readFileSync(path.join(files.dir, name), "utf8"));

test("a pending join round-trips and is cleared once spent", () => {
  const files = fresh();
  assert.equal(files.readPendingJoin(), undefined);
  files.writePendingJoin({ ticket: "abc_-123", hubWs: "wss://hub.example/tunnel", savedAt: 7 });
  assert.deepEqual(files.readPendingJoin(), { ticket: "abc_-123", hubWs: "wss://hub.example/tunnel", savedAt: 7 });
  // A file of an earlier release names a Room: it is not read back.
  writeFileSync(path.join(files.dir, "pending-join.json"), JSON.stringify({ ticket: "old", room: "Lab", savedAt: 6 }));
  assert.deepEqual(files.readPendingJoin(), { ticket: "old", savedAt: 6 });
  files.writePendingJoin({ ticket: "bare", savedAt: 8 });
  assert.deepEqual(files.readPendingJoin(), { ticket: "bare", savedAt: 8 });
  files.clearPendingJoin();
  assert.equal(files.readPendingJoin(), undefined);
  assert.equal(existsSync(path.join(files.dir, PENDING_JOIN_FILE)), false);
});

test("a pending join without a ticket, or an unreadable file, reads as absent", () => {
  const files = fresh();
  writeFileSync(path.join(files.dir, PENDING_JOIN_FILE), "{not json");
  assert.equal(files.readPendingJoin(), undefined);
  writeFileSync(path.join(files.dir, PENDING_JOIN_FILE), JSON.stringify({ hubWs: "wss://hub.example/tunnel" }));
  assert.equal(files.readPendingJoin(), undefined);
  writeFileSync(path.join(files.dir, PENDING_JOIN_FILE), JSON.stringify({ ticket: "t", savedAt: "x" }));
  assert.deepEqual(files.readPendingJoin(), { ticket: "t", savedAt: 0 });
});

test("machine.json: the runtime name merges into the gate's document; an earlier release's room is kept, not read", () => {
  const files = fresh();
  writeFileSync(path.join(files.dir, MACHINE_FILE), JSON.stringify({ room: "Home", name: "from-gate", extra: 1 }));
  assert.deepEqual(files.readMachine(), { name: "from-gate" }, "the Hub has no Rooms since 2026-12-05");
  files.updateMachine({ name: "Desk" });
  const doc = read(files, MACHINE_FILE);
  assert.deepEqual(doc, { room: "Home", name: "Desk", extra: 1 });
  files.updateMachine({ hub: "wss://hub.example/tunnel" });
  assert.deepEqual(files.readMachine(), { name: "Desk", hub: "wss://hub.example/tunnel" });
  files.updateMachine({ hub: null });
  assert.deepEqual(files.readMachine(), { name: "Desk" });
  files.updateMachine({ name: "" });
  assert.equal(files.readMachine().name, "Desk", "an empty value changes nothing");
});

test("the Hub pin: written with the /tunnel URL and the origin, read back, cleared", () => {
  const files = fresh();
  assert.equal(files.readHubPin(), undefined);
  files.writeHubPin({ hubWs: "wss://hub.example/tunnel", origin: "https://hub.example" });
  const pin = read(files, HUB_PIN_FILE);
  assert.equal(pin.hubWs, "wss://hub.example/tunnel");
  assert.equal(pin.origin, "https://hub.example");
  assert.equal(typeof pin.pinnedAt, "number");
  assert.deepEqual(files.readHubPin(), { hubWs: "wss://hub.example/tunnel", origin: "https://hub.example", pinnedAt: pin.pinnedAt });
  // The gate library's shape (hubWs + pinnedAt only) is read too, and the plugin's origin survives a rewrite.
  writeFileSync(path.join(files.dir, HUB_PIN_FILE), JSON.stringify({ hubWs: "ws://127.0.0.1:50591/tunnel", pinnedAt: 1 }));
  assert.deepEqual(files.readHubPin(), { hubWs: "ws://127.0.0.1:50591/tunnel", origin: "", pinnedAt: 1 });
  files.writeHubPin({ hubWs: "ws://127.0.0.1:50591/tunnel", origin: "http://127.0.0.1:50591" });
  assert.equal(files.readHubPin().pinnedAt, 1, "the merge keeps what was there");
  files.clearHubPin();
  assert.equal(files.readHubPin(), undefined);
});

test("leave deletes the device key, the pin and the pending link; the name stays, the Hub and an earlier release's room go", () => {
  const files = fresh();
  files.writePendingJoin({ ticket: "t", savedAt: 1 });
  files.writeHubPin({ hubWs: "wss://hub.example/tunnel", origin: "https://hub.example" });
  writeFileSync(path.join(files.dir, DEVICE_KEY_FILE), JSON.stringify({ deviceId: "dsh-0123456789ab" }));
  writeFileSync(path.join(files.dir, MACHINE_FILE), JSON.stringify({ name: "Desk", room: "Home", hub: "wss://hub.example/tunnel" }));
  files.leave();
  for (const name of [DEVICE_KEY_FILE, HUB_PIN_FILE, PENDING_JOIN_FILE]) assert.equal(existsSync(path.join(files.dir, name)), false, name);
  assert.deepEqual(read(files, MACHINE_FILE), { name: "Desk" });
  files.leave();
  assert.deepEqual(files.readMachine(), { name: "Desk" }, "leave is idempotent");
});
