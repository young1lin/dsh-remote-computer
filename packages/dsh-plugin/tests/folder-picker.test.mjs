// packages/dsh-plugin/tests/folder-picker.test.mjs
// The in-page workspace folder picker (host/folder-picker.ts) against a double of DSH's Loader:
// the auto picker's native pair is swapped for the browse pair in the in-memory root tree, the
// profile's Include is never written, and undoing it restarts the auto entry, which mounts its
// own choice again.
import { test } from "node:test";
import assert from "node:assert/strict";
import { loadModule } from "./bundle.mjs";

const { pinBrowsePicker, FolderPickerSwitch, autoPickerActive, AUTO_PICKER, NATIVE_PICKER, BROWSE_PICKER } = await loadModule("src/host/folder-picker.ts");

const ACTIVE = 2;
const silent = { info() {}, warn() {}, error() {}, debug() {} };
const fast = { intervalMs: 1, sleep: () => Promise.resolve() };

/**
 * A Loader double: `store` is the in-memory root tree; the profile's Include is one root entry
 * whose subtree holds the auto picker. DSH would write any change of the Include back to the
 * profile, so the tests check that its entries stay. `choice` is what the auto picker resolves
 * at each (re)start. The auto entry is loading (fiber state 1) until mountAuto() runs it.
 */
function makeLoader({ choice = "native", autoPresent = true, failCreate, stuck } = {}) {
  let next = 0;
  const events = [];
  const includeStore = {};
  const loader = {
    store: {},
    events,
    async create({ name }) {
      if (failCreate === name) throw new Error("cannot load " + name);
      const id = "e" + next++;
      // `stuck` names a package whose fiber settles without running (0: PENDING, waiting for a service).
      const fiber = { state: stuck === name ? 0 : ACTIVE, async await() {}, async restart() {}, dispose() { fiber.state = 4; events.push("dispose " + name); return Promise.resolve(); } };
      loader.store[id] = { options: { id, name }, fiber };
      events.push("create " + name);
      return id;
    },
    remove(id) {
      if (!loader.store[id]) throw new Error("cannot resolve entry " + id);
      events.push("remove " + loader.store[id].options.name);
      delete loader.store[id];
    },
    resolve(id) {
      const entry = loader.store[id];
      if (!entry) throw new Error("cannot resolve entry " + id);
      return entry;
    },
  };
  // The auto picker: its (re)start mounts the pair it resolves into the root tree and keeps their ids.
  let ownIds = [];
  const auto = {
    options: { id: "directory-picker", name: AUTO_PICKER },
    fiber: {
      state: 1,
      async await() {},
      dispose() {},
      async restart() {
        events.push("restart auto");
        for (const id of ownIds.reverse()) if (loader.store[id]) { loader.store[id].fiber.dispose(); loader.remove(id); }
        ownIds = [];
        for (const name of choice === "native" ? NATIVE_PICKER : BROWSE_PICKER) ownIds.push(await loader.create({ name }));
      },
    },
  };
  if (autoPresent) includeStore["directory-picker"] = auto;
  loader.store.profile = { options: { id: "profile", name: "include" }, subtree: { store: includeStore } };
  loader.mountAuto = async () => { await auto.fiber.restart(); auto.fiber.state = ACTIVE; events.length = 0; };
  loader.names = () => Object.values(loader.store).map((entry) => entry.options.name).filter((name) => name !== "include").sort();
  return loader;
}

test("the native pair is swapped for the browse pair, and undoing it puts DSH's choice back", async () => {
  const loader = makeLoader();
  await loader.mountAuto();
  const states = [];
  const undo = pinBrowsePicker(loader, silent, (state) => states.push(state), fast);
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.deepEqual(loader.names(), [...BROWSE_PICKER].sort());
  assert.deepEqual(loader.events, [
    "dispose " + NATIVE_PICKER[1], "remove " + NATIVE_PICKER[1],
    "dispose " + NATIVE_PICKER[0], "remove " + NATIVE_PICKER[0],
    "create " + BROWSE_PICKER[0], "create " + BROWSE_PICKER[1],
  ], "surface out before backend, backend in before surface");
  assert.deepEqual(states, ["pending", "in-page"]);
  assert.ok(loader.store.profile.subtree.store["directory-picker"], "the profile's auto entry stays");

  loader.events.length = 0;
  await undo();
  assert.deepEqual(loader.names(), [...NATIVE_PICKER].sort());
  assert.equal(loader.events.filter((event) => event === "restart auto").length, 1);
  assert.ok(loader.events.indexOf("remove " + BROWSE_PICKER[0]) < loader.events.indexOf("restart auto"), "the browse pair goes before the auto entry mounts again");
});

test("a picker mounted after the plugin started is swapped once it appears", async () => {
  const loader = makeLoader();
  const states = [];
  let looks = 0;
  const undo = pinBrowsePicker(loader, silent, (state) => states.push(state), {
    attempts: 50,
    sleep: async () => { if (++looks === 3) await loader.mountAuto(); },
  });
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.deepEqual(loader.names(), [...BROWSE_PICKER].sort());
  assert.deepEqual(states, ["pending", "in-page"]);
  await undo();
});

test("when DSH already chose the browse pair, nothing is touched", async () => {
  const loader = makeLoader({ choice: "browse" });
  await loader.mountAuto();
  const states = [];
  const undo = pinBrowsePicker(loader, silent, (state) => states.push(state), fast);
  await new Promise((resolve) => setTimeout(resolve, 20));
  await undo();
  assert.deepEqual(loader.events, []);
  assert.deepEqual(states, ["pending", "in-page"]);
});

test("without the auto picker (another composition), the plugin leaves the picker as it is", async () => {
  const loader = makeLoader({ autoPresent: false });
  // A native pair pinned by the profile itself lives in the Include, never in the root tree.
  loader.store.profile.subtree.store.pinned = { options: { id: "pinned", name: NATIVE_PICKER[0] }, fiber: { state: ACTIVE } };
  const states = [];
  const undo = pinBrowsePicker(loader, silent, (state) => states.push(state), { ...fast, attempts: 5 });
  await new Promise((resolve) => setTimeout(resolve, 20));
  await undo();
  assert.deepEqual(states, ["pending", "not-found"]);
  assert.deepEqual(loader.events, []);
  assert.ok(loader.store.profile.subtree.store.pinned, "a picker the profile pins stays");
});

test("a browse pair that fails to load is rolled back and DSH's picker comes back", async () => {
  const loader = makeLoader({ failCreate: BROWSE_PICKER[1] });
  await loader.mountAuto();
  const states = [];
  const undo = pinBrowsePicker(loader, silent, (state) => states.push(state), fast);
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.deepEqual(states, ["pending", "failed"]);
  assert.deepEqual(loader.names(), [...NATIVE_PICKER].sort(), "the system dialog serves picks again");
  loader.events.length = 0;
  await undo();
  assert.deepEqual(loader.events, [], "undoing after a rollback does nothing more");
});

test("a browse entry that settles without running counts as a failed swap and is undone", async () => {
  // DSH's activation check after a settings write would report such an entry; the plugin must not leave it.
  const loader = makeLoader({ stuck: BROWSE_PICKER[0] });
  await loader.mountAuto();
  const states = [];
  const undo = pinBrowsePicker(loader, silent, (state) => states.push(state), fast);
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.deepEqual(states, ["pending", "failed"]);
  assert.deepEqual(loader.names(), [...NATIVE_PICKER].sort(), "no browse entry is left and the system dialog serves picks again");
  assert.ok(!loader.events.includes("create " + BROWSE_PICKER[1]), "the surface is not mounted over a backend that did not start");
  await undo();
});

test("undoing while the swap still waits for DSH's picker stops it without touching anything", async () => {
  const loader = makeLoader();
  const states = [];
  const undo = pinBrowsePicker(loader, silent, (state) => states.push(state), { attempts: 1000, sleep: () => new Promise((resolve) => setTimeout(resolve, 1)) });
  await undo();
  await loader.mountAuto();
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.deepEqual(loader.names(), [...NATIVE_PICKER].sort());
  assert.deepEqual(states, ["pending"]);
});

test("the switch follows the setting: off puts DSH's picker back, on swaps again, the plugin's stop restores", async () => {
  const loader = makeLoader();
  await loader.mountAuto();
  const states = [];
  const picker = new FolderPickerSwitch(loader, silent, (state) => states.push(state), fast);
  await picker.set(true);
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.deepEqual(loader.names(), [...BROWSE_PICKER].sort());
  await picker.set(false);
  assert.deepEqual(loader.names(), [...NATIVE_PICKER].sort());
  assert.equal(states.at(-1), "dsh");
  await picker.set(true);
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.deepEqual(loader.names(), [...BROWSE_PICKER].sort());
  assert.equal(states.at(-1), "in-page");
  await picker.dispose();
  assert.deepEqual(loader.names(), [...NATIVE_PICKER].sort());
  await picker.set(true);
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.deepEqual(loader.names(), [...NATIVE_PICKER].sort(), "nothing happens after the plugin stopped");
});

test("quick changes are applied in order and leave one pair mounted", async () => {
  const loader = makeLoader();
  await loader.mountAuto();
  const picker = new FolderPickerSwitch(loader, silent, () => {}, fast);
  const done = [picker.set(true), picker.set(false), picker.set(true), picker.set(true), picker.set(false), picker.set(true)];
  await Promise.all(done);
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.deepEqual(loader.names(), [...BROWSE_PICKER].sort());
  await picker.dispose();
  assert.deepEqual(loader.names(), [...NATIVE_PICKER].sort());
});

test("a running auto entry without either pair is left alone at once, with no waiting", async () => {
  const loader = makeLoader();
  await loader.mountAuto();
  for (const entry of Object.values(loader.store)) if (entry.options.name !== "include") delete loader.store[entry.options.id];
  assert.equal(autoPickerActive(loader), true);
  const states = [];
  let looks = 0;
  const undo = pinBrowsePicker(loader, silent, (state) => states.push(state), { attempts: 100, sleep: async () => { looks++; } });
  await undo.settled;
  assert.deepEqual(states, ["pending", "not-found"]);
  assert.equal(looks, 0, "no polling once DSH's picker runs");
  await undo();
});

test("settled() resolves once the first swap is done, so the plugin's activation can include it", async () => {
  const loader = makeLoader();
  await loader.mountAuto();
  const picker = new FolderPickerSwitch(loader, silent, () => {}, fast);
  void picker.set(true);
  await picker.settled();
  assert.deepEqual(loader.names(), [...BROWSE_PICKER].sort(), "no tick later: the pair is in place when settled() resolves");
  assert.ok(Object.values(loader.store).every((entry) => entry.options.name === "include" || entry.fiber.state === ACTIVE));
  await picker.dispose();
  assert.equal(autoPickerActive(makeLoader()), false, "a loading auto entry does not count as running");
});

test("a switch that starts off leaves DSH's picker untouched and says so", async () => {
  const loader = makeLoader();
  await loader.mountAuto();
  const states = [];
  const picker = new FolderPickerSwitch(loader, silent, (state) => states.push(state), fast);
  await picker.set(false);
  await picker.dispose();
  assert.deepEqual(states, ["dsh"]);
  assert.deepEqual(loader.events, []);
});
