// packages/dsh-plugin/tests/gate-join.test.mjs
// The gate library as the plugin uses it: parseJoin on the Hub's add-machine link
// (<origin>/add#ticket=<t>&hub=<key id>), a bare code, pasted text, garbage; the
// matching code (six digits of the ticket and the device key, the contract vectors); and the
// agreement between the library's Hub normalization and the plugin's, since both compare the pin.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { loadModule } from "./bundle.mjs";

const gate = await loadModule("tests/doubles/gate-join-entry.ts");
const LINK = "https://hub.example/add#ticket=ticket_1-A&hub=key-7";

test("parseJoin: the add-machine link gives the ticket, the Hub (as the plugin normalizes it) and the key id", () => {
  const parsed = gate.parseJoin(LINK);
  assert.equal(parsed.ticket, "ticket_1-A");
  assert.equal(parsed.hubKeyId, "key-7");
  assert.equal("room" in parsed, false, "the machine joins under the ticket's account; the Hub has no Rooms");
  assert.equal(gate.tunnelOf(parsed.hubWs), "wss://hub.example/tunnel", "whatever form the library names the Hub in, the plugin resolves the same /tunnel URL");
  assert.deepEqual(gate.parseJoin("  " + LINK + "\n"), parsed, "surrounding whitespace is nothing");
  const pasted = "Join this machine:\n" + LINK + "\n(the link works once)";
  assert.equal(gate.parseJoin(pasted).ticket, "ticket_1-A");
  // A link of an earlier release still names a Room: it is ignored.
  const local = gate.parseJoin("http://127.0.0.1:50591/add#ticket=abc&room=Lab");
  assert.equal(local.ticket, "abc");
  assert.equal("room" in local, false);
  assert.equal(gate.tunnelOf(local.hubWs), "ws://127.0.0.1:50591/tunnel");
});

test("parseJoin: a bare code is a ticket without a Hub; garbage throws TypeError", () => {
  assert.deepEqual(gate.parseJoin("abc_-123"), { ticket: "abc_-123" });
  for (const garbage of ["", "   ", "not a link at all", "ticket=", "see https://hub.example/machines"]) {
    assert.throws(() => gate.parseJoin(garbage), TypeError, garbage);
  }
  assert.throws(() => gate.parseJoin(42), TypeError);
});

test("matchCode: the six digits of the ticket and the device key, as the Hub and the Rust gate compute them (contract vectors)", () => {
  const vectors = JSON.parse(readFileSync(new URL("../../../crates/page-tunnel/vectors/match-code-v0.json", import.meta.url), "utf8"));
  assert.ok(vectors.cases.length >= 4);
  for (const entry of vectors.cases) {
    assert.equal(gate.matchCode(entry.ticket, Buffer.from(entry.publicKeyHex, "hex")), entry.code, entry.ticket);
  }
  const key = new Uint8Array(32).fill(7);
  assert.equal(gate.matchCode("ticket_1-A", key), gate.matchCode("ticket_1-A", key), "deterministic");
  assert.notEqual(gate.matchCode("ticket_1-A", key), gate.matchCode("ticket_1-A", new Uint8Array(32).fill(8)), "another key, another code");
});

test("the plugin and the library normalize a Hub to the same /tunnel URL", () => {
  for (const hub of ["wss://hub.example/tunnel", "wss://Hub.Example:443/tunnel", "ws://127.0.0.1:50591", "ws://[::1]:50591/tunnel", "wss://hub.example:8443/tunnel/"]) {
    const library = gate.tunnelUrl(hub);
    assert.equal(library.ok, true, hub + ": " + (library.ok ? "" : library.error));
    assert.equal(gate.tunnelOf(hub), library.value, hub);
  }
  assert.equal(gate.tunnelOf("https://hub.example"), "wss://hub.example/tunnel", "the http form is the wss tunnel");
});
