// packages/dsh-plugin/tests/config.test.mjs
// The Loader-row Config: its defaults, the accepted Hub address forms, and the refusals.
// Run: node --test packages/dsh-plugin/tests/*.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { loadModule } from "./bundle.mjs";

const { Config, resolveConfig } = await loadModule("src/host/config.ts");

test("config defaults: enabled, an empty Hub address, an empty name and the in-page folder picker", () => {
  for (const raw of [undefined, null, {}, "nonsense"]) {
    const { browseDirectoryPicker, ...rest } = resolveConfig(raw);
    assert.deepEqual(rest, { enabled: true, hubUrl: "", machineName: "" }, String(raw));
    assert.equal(browseDirectoryPicker.get(), true, String(raw));
  }
  assert.equal(Config({}).browseDirectoryPicker.get(), true);
  assert.equal(resolveConfig({ browseDirectoryPicker: false }).browseDirectoryPicker.get(), false, "the switch turns it off");
  assert.equal(Config({}).hubUrl, "");
  assert.equal(Config({}).machineName, "");
  assert.equal(Config({}).enabled, true);
});

test("the Hub address is trimmed and accepted in every form the settings describe", () => {
  const forms = ["wss://hub.example/tunnel", "https://hub.example", "ws://127.0.0.1:50591", "http://[::1]:50591/", "wss://hub.example/add#ticket=t"];
  for (const hubUrl of forms) assert.equal(resolveConfig({ hubUrl: "  " + hubUrl + "\n" }).hubUrl, hubUrl, hubUrl);
});

test("a Hub address that names no Hub is refused loudly", () => {
  for (const hubUrl of ["hub.example", "ftp://hub.example", "wss://", "a ticket", "https://user:pw@hub.example"]) {
    assert.throws(() => resolveConfig({ hubUrl }), /hubUrl must be/, hubUrl);
  }
});

test("a Hub on another machine is set over TLS only; ws:// and http:// stay for a Hub on this machine", () => {
  for (const hubUrl of ["ws://hub.example/tunnel", "http://hub.example", "http://192.168.1.20:50590", "ws://[2001:db8::1]:50590"]) {
    assert.throws(() => resolveConfig({ hubUrl }), /hubUrl: the Hub at .* is reached over TLS only/, hubUrl);
  }
  for (const hubUrl of ["ws://localhost:50590", "http://127.0.0.1:50590", "http://[::1]:50590", "https://192.168.1.20"]) {
    assert.equal(resolveConfig({ hubUrl }).hubUrl, hubUrl, hubUrl);
  }
});

test("the name is trimmed; a control character or past 60 characters is refused; enabled false sticks", () => {
  assert.equal(resolveConfig({ machineName: "  Desk  " }).machineName, "Desk");
  assert.throws(() => resolveConfig({ machineName: "x".repeat(61) }), /machineName/);
  assert.throws(() => resolveConfig({ machineName: "a\nb" }), /machineName/);
  assert.equal(resolveConfig({ machineName: "   " }).machineName, "");
  assert.equal(resolveConfig({ enabled: false }).enabled, false);
});

test("the folder picker's switch is the one volatile field, so DSH's settings form lists it and changes it live", () => {
  const volatile = Object.entries(Config.dict).filter(([, field]) => field.meta.volatile).map(([key]) => key);
  assert.deepEqual(volatile, ["browseDirectoryPicker"]);
});

test("the reference the Host parsed is kept: a change the Loader commits into it is read at once", () => {
  // What the Host hands apply(): the row parsed by Config, with the Loader's live reference in it.
  const parsed = Config({ browseDirectoryPicker: true });
  const cfg = resolveConfig(parsed);
  assert.equal(cfg.browseDirectoryPicker.get(), true);
  // cosmokit updateVolatile, as the Loader runs it for a volatile-only change.
  parsed.browseDirectoryPicker[Symbol.for("cosmokit.volatile.write")](false);
  assert.equal(cfg.browseDirectoryPicker.get(), false);
  parsed.browseDirectoryPicker[Symbol.for("cosmokit.volatile.write")](true);
  assert.equal(cfg.browseDirectoryPicker.get(), true);
});
