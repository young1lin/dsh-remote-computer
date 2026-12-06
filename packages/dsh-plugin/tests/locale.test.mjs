// packages/dsh-plugin/tests/locale.test.mjs
// The words of the page: both tables hold the same keys with the same placeholders, English is
// what a page speaks without a translator, and what the plugin asks of DSH's locale service is
// what the service of 0.2.2-rc.5 gives (lib/client/index.d.ts; the fake below keeps its rules).
import { test } from "node:test";
import assert from "node:assert/strict";
import { loadModule } from "./bundle.mjs";

const { en } = await loadModule("src/client/locales/en.ts");
const { zh } = await loadModule("src/client/locales/zh.ts");
const locale = await loadModule("src/client/locale.ts");
const words = await loadModule("src/client/state-words.ts");
const settings = await loadModule("src/client/row-settings.ts");

const placeholders = (text) => (text.match(/\{\w+\}/g) ?? []).sort();

/** DSH's LocaleRuntime as 0.2.2-rc.5 behaves: a table per namespace and language, a chain that ends in English, the key itself when nothing has it, one translator per namespace for as long as the service lives, a new snapshot on every change. */
function fakeDsh(active = "en") {
  const tables = new Map();
  const listeners = new Set();
  const translators = new Map();
  const runtime = {
    snapshot: { active, revision: 0 },
    registrations: 0,
    register(namespace, dictionaries) {
      runtime.registrations += 1;
      const table = tables.get(namespace);
      if (table?.has(Object.keys(dictionaries)[0])) throw new Error("namespace already has that language");
      tables.set(namespace, new Map(Object.entries(dictionaries)));
      return () => tables.delete(namespace);
    },
    bind(namespace) {
      if (!translators.has(namespace)) {
        translators.set(namespace, (key, params) => {
          const chain = runtime.snapshot.active === "en" ? ["en"] : [runtime.snapshot.active, "en"];
          const table = tables.get(namespace);
          let template = key;
          for (const language of chain) {
            if (table?.has(language) && key in table.get(language)) {
              template = table.get(language)[key];
              break;
            }
          }
          return params ? template.replace(/\{(\w+)\}/g, (whole, name) => (name in params ? String(params[name]) : whole)) : template;
        });
      }
      return translators.get(namespace);
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    getSnapshot() {
      return runtime.snapshot;
    },
    choose(active) {
      runtime.snapshot = { active, revision: runtime.snapshot.revision + 1 };
      for (const listener of [...listeners]) listener();
    },
    listeners,
  };
  return runtime;
}

/** A client context over the locale service (or none) that keeps the disposers of the effects it is given. */
function fakeCtx(runtime) {
  const state = { disposers: [], given: runtime };
  return {
    state,
    get: (name) => (name === "locale" ? state.given : undefined),
    effect: (run) => {
      const dispose = run();
      state.disposers.push(dispose);
      return dispose;
    },
  };
}

test("the two tables hold the same keys, none empty, with the same placeholders", () => {
  assert.deepEqual(Object.keys(zh).sort(), Object.keys(en).sort());
  for (const key of Object.keys(en)) {
    assert.ok(en[key].length > 0, key);
    assert.ok(zh[key].length > 0, key);
    assert.deepEqual(placeholders(zh[key]), placeholders(en[key]), key);
  }
});

test("without DSH's locale service the page speaks English, and nothing is asked of the context before a page needs a word", () => {
  const page = locale.installWords(fakeCtx(undefined));
  assert.equal(page.t("state.stopped.title"), "Stopped");
  assert.equal(page.language(), "en");
  assert.equal(page.t("page.read_error", { reason: "timeout" }), "The Host did not answer its status: timeout");
  assert.equal(page.t("page.read_error"), "The Host did not answer its status: {reason}", "a placeholder without a param stays as written");
  assert.deepEqual(locale.englishWords.t("state.stopped.title"), "Stopped");
});

test("with the service the tables are registered under the plugin's namespace and the page follows DSH's language", () => {
  const runtime = fakeDsh();
  const ctx = fakeCtx(runtime);
  const page = locale.installWords(ctx);
  assert.equal(ctx.state.disposers.length, 0, "nothing happens until the first word");
  assert.equal(page.t("state.stopped.title"), "Stopped");
  assert.equal(runtime.registrations, 1);
  assert.equal(page.t("state.stopped.title"), "Stopped", "the same translator is kept");
  assert.equal(runtime.registrations, 1, "registered once");

  const before = page.getSnapshot();
  let renders = 0;
  const unsubscribe = page.subscribe(() => {
    renders += 1;
  });
  runtime.choose("zh");
  assert.equal(renders, 1, "a change of language renders the page again");
  assert.notEqual(page.getSnapshot(), before, "and is a new snapshot");
  assert.equal(page.t("state.stopped.title"), zh["state.stopped.title"]);
  assert.equal(page.language(), "zh-CN");
  const grant = page.t("state.grant.expires", { date: "2026-12-31" });
  assert.equal(page.t("state.paired.line", { grant }), zh["state.paired.line"].replace("{grant}", grant));
  // A language the plugin has no table for reads English, where the service's chain ends.
  runtime.choose("ja");
  assert.equal(page.t("state.stopped.title"), "Stopped");
  assert.equal(page.language(), "en");

  unsubscribe();
  runtime.choose("en");
  assert.equal(renders, 2, "an unsubscribed page is not told");
});

test("a service that appears after the plugin started is picked up by the page already mounted", () => {
  const ctx = fakeCtx(undefined);
  const page = locale.installWords(ctx);
  let renders = 0;
  page.subscribe(() => {
    renders += 1;
  });
  assert.equal(page.t("state.stopped.title"), "Stopped");
  const runtime = fakeDsh("zh");
  ctx.state.given = runtime;
  // The page asks for a word again (a render, or the subscription DSH's shell makes on a change).
  assert.equal(page.subscribe(() => {}) instanceof Function, true);
  assert.equal(page.t("state.stopped.title"), zh["state.stopped.title"]);
  assert.equal(renders, 1, "the page already mounted is rendered again, in the new language");
});

test("the registration and the subscription go with the plugin", () => {
  const runtime = fakeDsh("zh");
  const ctx = fakeCtx(runtime);
  const page = locale.installWords(ctx);
  page.t("state.stopped.title");
  let renders = 0;
  page.subscribe(() => {
    renders += 1;
  });
  assert.equal(runtime.listeners.size, 1);
  for (const dispose of ctx.state.disposers) dispose();
  assert.equal(runtime.listeners.size, 0, "the plugin no longer listens to DSH's language");
  runtime.choose("en");
  assert.equal(renders, 0);
  // A page still mounted while the plugin goes away: its context takes no effect any more.
  const lines = [];
  ctx.effect = () => {
    throw Object.assign(new Error("cannot create effect on inactive context"), { code: "INACTIVE_EFFECT" });
  };
  ctx.logger = { error: (line) => lines.push(line) };
  assert.equal(page.t("state.stopped.title"), en["state.stopped.title"], "the words are English, never the key");
  assert.equal(page.language(), "en");
  assert.equal(runtime.listeners.size, 0, "nothing is asked of DSH again");
  assert.equal(lines.length, 0, "the going away is expected, not an error");
});

test("a replaced locale service is attached again, and lost tables are registered again", () => {
  const first = fakeDsh("zh");
  const ctx = fakeCtx(first);
  const page = locale.installWords(ctx);
  let renders = 0;
  page.subscribe(() => {
    renders += 1;
  });
  assert.equal(page.t("state.stopped.title"), zh["state.stopped.title"]);
  // DSH replaces the plugin that provides the service: the old tables go with it.
  for (const dispose of ctx.state.disposers.splice(0)) dispose();
  assert.equal(first.listeners.size, 0);
  const rendered = renders;
  const second = fakeDsh("zh");
  ctx.state.given = second;
  assert.equal(page.t("state.stopped.title"), zh["state.stopped.title"], "the dictionaries are registered on the new service");
  assert.equal(second.registrations, 1);
  assert.equal(second.listeners.size, 1);
  assert.equal(page.language(), "zh-CN");
  assert.equal(renders, rendered + 1, "the page already mounted is rendered again");
  // The same service loses the tables: nothing shows a key that is gone.
  for (const dispose of ctx.state.disposers.splice(0)) dispose();
  assert.equal(second.listeners.size, 0);
  assert.equal(page.t("state.stopped.title"), zh["state.stopped.title"], "registered again on the service that is there");
  assert.equal(second.registrations, 2);
  assert.equal(second.listeners.size, 1);
  second.choose("en");
  assert.equal(page.t("state.stopped.title"), en["state.stopped.title"]);
});

test("one refusal is logged once and leaves the page in English", () => {
  const lines = [];
  const refusing = { get: (name) => (name === "locale" ? fakeDsh() : undefined), effect: () => { throw new Error("effect refused"); }, logger: { error: (line) => lines.push(line) } };
  const page = locale.installWords(refusing);
  assert.equal(page.t("state.stopped.title"), "Stopped");
  assert.equal(page.t("state.stopped.title"), "Stopped");
  assert.equal(lines.length, 1);
  assert.match(lines[0], /effect refused/);
});

test("the state card and the picker's words read the same through a page's translator", () => {
  const base = { hubUrl: "", machineName: "" };
  const page = locale.installWords(fakeCtx(fakeDsh("zh")));
  const card = words.stateView({ ...base, state: "stopped" }, page.t);
  assert.deepEqual(card, { title: zh["state.stopped.title"], badge: zh["state.stopped.badge"], tone: "idle", lines: [zh["state.stopped.line"]] });
  assert.equal(words.stateView({ ...base, state: "idle" }, page.t).title, zh["state.not_configured.title"]);
  assert.equal(settings.folderPickerWords("dsh", page.t), zh["picker.state.dsh"]);
  // No translator: English, as the tests of the words read it.
  assert.equal(words.stateView({ ...base, state: "stopped" }).title, "Stopped");
  assert.notEqual(card.title, "Stopped", "the Chinese table really says something else");
});

test("the Intl tag follows DSH's language ids", () => {
  assert.equal(locale.intlTag("zh"), "zh-CN");
  assert.equal(locale.intlTag("zh-TW"), "zh-CN");
  assert.equal(locale.intlTag("en"), "en");
  assert.equal(locale.intlTag("en-US"), "en");
  assert.equal(locale.intlTag("ja"), "en");
});
