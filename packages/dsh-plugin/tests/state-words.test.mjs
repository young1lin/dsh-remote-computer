// packages/dsh-plugin/tests/state-words.test.mjs
// The state in plain words (what the status card says), the Hub's page origin, the pin
// comparison, the matching code's print form and the name rule.
import { test } from "node:test";
import assert from "node:assert/strict";
import { loadModule } from "./bundle.mjs";

const shared = await loadModule("src/shared/status.ts");
const words = await loadModule("src/client/state-words.ts");
const base = { hubUrl: "", machineName: "" };

test("every state has its plain words and a tone", () => {
  const view = (state, extra = {}) => words.stateView({ ...base, state, ...extra });
  assert.deepEqual(view("idle"), { title: "Not configured", badge: "Not configured", tone: "idle", lines: ["Paste the add-machine link from your Hub below."] });
  assert.equal(view("idle", { hubUrl: "wss://hub.example/tunnel" }).title, "Not joined to a Hub");
  assert.equal(view("idle", { hubUrl: "wss://hub.example/tunnel" }).badge, "Not joined");
  assert.deepEqual(view("connecting", { hubUrl: "wss://hub.example/tunnel" }), { title: "Connecting", badge: "Connecting", tone: "ongoing", lines: ["Reaching the Hub at wss://hub.example/tunnel..."] });
  const joined = view("joined", { hubUrl: "wss://hub.example/tunnel", name: "Desk" });
  assert.equal(joined.title, "Joined as Desk");
  assert.equal(joined.tone, "done");
  assert.equal(joined.hubPage, "https://hub.example/machines");
  assert.deepEqual(joined.lines, ["Open it from your Hub: https://hub.example/machines"]);
  assert.equal(view("joined", { name: "" }).title, "Joined");
  // Right after a join on a link: the code waits for the Hub's confirmation; then the page says Paired with the grant's end.
  const waiting = view("joined", { hubUrl: "wss://hub.example/tunnel", name: "Desk", matchCode: "000123" });
  assert.equal(waiting.title, "Paired, waiting for the Hub to confirm the code 000 123");
  assert.equal(waiting.tone, "ongoing");
  assert.equal(waiting.badge, "Waiting for the Hub");
  assert.deepEqual(waiting.lines, ["Joined as Desk.", "Compare it with the Hub page and confirm there."]);
  assert.equal(waiting.hubPage, "https://hub.example/machines");
  const confirmed = view("joined", { hubUrl: "wss://hub.example/tunnel", name: "Desk", matchCode: "000123", grantExpiresAtMs: Date.UTC(2026, 3, 1) });
  assert.equal(confirmed.title, "Paired as Desk");
  assert.equal(confirmed.tone, "done");
  assert.equal(confirmed.badge, "Paired");
  assert.equal(joined.badge, "Joined");
  assert.deepEqual(confirmed.lines, ["The Hub confirmed this machine: its grant expires 2026-04-01.", "Open it from your Hub: https://hub.example/machines"]);
  assert.equal(view("joined", { name: "Desk", grantExpiresAtMs: null }).title, "Paired as Desk");
  assert.match(view("joined", { grantExpiresAtMs: null }).lines[0], /never expires/);
  const nameless = view("joined", { matchCode: "000123" });
  assert.equal(nameless.title, "Paired, waiting for the Hub to confirm the code 000 123", "a missing name is no problem");
  assert.deepEqual(nameless.lines, ["", "Compare it with the Hub page and confirm there."]);
  assert.equal(shared.waitingForConfirmation({ state: "joined", matchCode: "000123" }), true);
  assert.equal(shared.waitingForConfirmation({ state: "joined", matchCode: "000123", grantExpiresAtMs: null }), false);
  assert.equal(shared.waitingForConfirmation({ state: "joined", matchCode: undefined, grantExpiresAtMs: undefined }), false, "a restart with no link is not a fresh join");
  assert.equal(shared.waitingForConfirmation({ state: "connecting", matchCode: "000123" }), false);
  const bad = view("bad-ticket");
  assert.equal(bad.title, "Bad link");
  assert.equal(bad.tone, "error");
  assert.deepEqual(bad.lines, ["The link is invalid, used or expired - ask for a new one"]);
  const changed = view("hub-changed");
  assert.equal(changed.title, "Hub changed");
  assert.deepEqual(changed.lines, ["This Hub is not the one this machine joined. If that is intended, leave and join again with a new link"]);
  const revoked = view("revoked");
  assert.equal(revoked.title, "Removed from the Hub");
  assert.equal(revoked.tone, "error");
  assert.match(revoked.lines[0], /device key and the Hub pin were deleted/);
  const offline = view("offline");
  assert.equal(offline.title, "Offline");
  assert.equal(offline.tone, "warning");
  assert.match(offline.lines[0], /retrying/);
  assert.equal(view("stopped").title, "Stopped");
  assert.equal(view("no-web-server").title, "This DSH has no web server");
  assert.equal(revoked.badge, "Removed");
  for (const state of [...shared.GATE_STATES, "no-web-server"]) {
    assert.ok(["idle", "ongoing", "done", "error", "warning"].includes(view(state).tone), state);
    assert.ok(view(state).badge.length > 0 && view(state).badge.length <= 20, "a short tag word: " + state);
  }
  assert.equal(words.toneOf("joined"), "done");
  assert.equal(words.toneOf(undefined), "idle");
});

test("the Hub's /tunnel URL and page origin from every address form; a bare ticket names none", () => {
  assert.equal(shared.tunnelOf("wss://hub.example/tunnel"), "wss://hub.example/tunnel");
  assert.equal(shared.originOf("wss://hub.example/tunnel"), "https://hub.example");
  assert.equal(shared.tunnelOf("https://Hub.Example:443"), "wss://hub.example/tunnel");
  assert.equal(shared.originOf("https://Hub.Example:443"), "https://hub.example");
  assert.equal(shared.tunnelOf("ws://127.0.0.1:50591/tunnel"), "ws://127.0.0.1:50591/tunnel");
  assert.equal(shared.originOf("ws://127.0.0.1:50591/tunnel"), "http://127.0.0.1:50591");
  const link = "http://[::1]:50591/add#ticket=abc&room=Home&hub=k1";
  assert.equal(shared.tunnelOf(link), "ws://[::1]:50591/tunnel");
  assert.equal(shared.originOf(link), "http://[::1]:50591");
  assert.equal(shared.tunnelOf("  WSS://hub.example  "), "wss://hub.example/tunnel");
  for (const text of ["abc123", "hub.example", "", "wss://", "ftp://hub.example", "https://u:p@hub.example"]) {
    assert.equal(shared.tunnelOf(text), undefined, text);
    assert.equal(shared.originOf(text), undefined, text);
  }
  assert.equal(words.hubPageOf("wss://hub.example/tunnel"), "https://hub.example/machines");
  assert.equal(words.hubPageOf("abc"), undefined);
});

test("the pin: no pin joins anywhere; the same /tunnel URL passes; another Host or port is a changed Hub", () => {
  const pin = { hubWs: "wss://hub.example/tunnel", origin: "https://hub.example" };
  assert.equal(shared.pinVerdict(undefined, "wss://other.example/tunnel"), "none");
  assert.equal(shared.pinVerdict(pin, "https://hub.example"), "ok");
  assert.equal(shared.pinVerdict(pin, "wss://hub.example:443/tunnel"), "ok");
  assert.equal(shared.pinVerdict(pin, "https://hub.example/add#ticket=t&room=Home"), "ok");
  assert.equal(shared.pinVerdict(pin, "http://hub.example/add#ticket=t&room=Home"), "changed");
  assert.equal(shared.pinVerdict(pin, "wss://other.example/tunnel"), "changed");
  assert.equal(shared.pinVerdict(pin, "wss://hub.example:8443/tunnel"), "changed");
  assert.equal(shared.pinVerdict(pin, "ws://hub.example/tunnel"), "changed");
  assert.equal(shared.pinVerdict(pin, "abc123"), "none");
});

test("the matching code prints as two groups of three; other texts pass through", () => {
  assert.equal(shared.formatMatchCode("000123"), "000 123");
  assert.equal(shared.formatMatchCode("999999"), "999 999");
  assert.equal(shared.formatMatchCode("12345"), "12345");
  assert.equal(words.matchCodeText("424242"), "424 242");
});

test("a name the Hub accepts: trimmed, 1..60 characters, no control characters", () => {
  assert.equal(shared.normalizeMachineName("  Desk  "), "Desk");
  assert.equal(shared.normalizeMachineName("x".repeat(60)).length, 60);
  for (const raw of ["", "   ", "x".repeat(61), "a\nb", "a\u0000b", "a\u007fb", 42, null, undefined]) assert.equal(shared.normalizeMachineName(raw), undefined, String(raw));
});

test("the state vocabularies: every gate state and the one plugin state", () => {
  assert.deepEqual([...shared.GATE_STATES], ["idle", "connecting", "joined", "bad-ticket", "hub-changed", "revoked", "offline", "stopped"]);
  for (const state of [...shared.GATE_STATES, "no-web-server"]) assert.equal(shared.isPluginState(state), true, state);
  assert.equal(shared.isPluginState("nope"), false);
  assert.equal(shared.isPluginState(undefined), false);
  assert.equal(shared.API_BASE, "/api/dsh-remote-computer");
  assert.equal(shared.STATUS_PATH, "/api/dsh-remote-computer/status");
  assert.equal(shared.JOIN_PATH, "/api/dsh-remote-computer/join");
  assert.equal(shared.NAME_PATH, "/api/dsh-remote-computer/name");
  assert.equal(shared.LEAVE_PATH, "/api/dsh-remote-computer/leave");
  assert.equal(shared.CLIENT_HEADER, "x-dsh-remote-computer");
  assert.equal(shared.GATE_HEADER, "x-dsh-remote-computer-gate");
});
