// packages/dsh-plugin/tests/row-settings.test.mjs
// The row's Configure page on DSH's Plugins page (client/row-settings.ts): its slot key, how it
// reads the form DSH hands it, the write it sends and the folder picker state in plain words.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { loadModule, ROOT } from "./bundle.mjs";

const rows = await loadModule("src/client/row-settings.ts");
const shared = await loadModule("src/shared/status.ts");

const formOf = (state, mutate = async () => true) => ({ state: { status: "ready", value: {}, revision: 3, writable: true, ...state }, mutate });

test("the slot key is the package name and the row id the bundle's patch declares", () => {
  const pkg = JSON.parse(readFileSync(path.join(ROOT, "package.json"), "utf8"));
  const patch = readFileSync(path.join(ROOT, "cordis.patch.yml"), "utf8");
  const rowId = /- id: ([\w-]+)/.exec(patch)?.[1];
  assert.equal(rows.ROW_CONFIG_KEY, pkg.name + "#" + rowId);
});

test("the panel's form is the row id's form of DSH's configForms service, and nothing else is read", () => {
  assert.equal(rows.ROW_CONFIG_KEY.split("#")[1], rows.SETTINGS_NAMESPACE);
  const live = { getSnapshot() {}, subscribe() { return () => {}; }, mutate: async () => true };
  const asked = [];
  const service = { forms: { [rows.SETTINGS_NAMESPACE]: live }, get(id) { asked.push(id); return this.forms[id]; } };
  assert.equal(rows.readLiveForm(service), live, "get is called on the service itself");
  assert.deepEqual(asked, ["dsh-remote-computer"]);
  assert.equal(rows.readLiveForm(undefined), undefined);
  assert.equal(rows.readLiveForm({}), undefined);
  assert.equal(rows.readLiveForm({ get() { throw new Error("no such entry"); } }), undefined);
  assert.equal(rows.readLiveForm({ get: () => ({ getSnapshot() {} }) }), undefined);
});

test("a switch that cannot be changed says why", () => {
  assert.match(rows.switchLockedWords(undefined), /cordis\.patch\.yml/);
  assert.match(rows.switchLockedWords(formOf({ status: "loading" })), /Reading/);
  assert.match(rows.switchLockedWords(formOf({ status: "unavailable" })), /does not offer/);
  assert.match(rows.switchLockedWords(formOf({ writable: false })), /read only/);
  assert.equal(rows.switchLockedWords(formOf({})), undefined);
});

test("only a form with a state and a mutate is read", () => {
  assert.equal(rows.readRowForm(undefined), undefined);
  assert.equal(rows.readRowForm(null), undefined);
  assert.equal(rows.readRowForm({ state: {} }), undefined);
  assert.equal(rows.readRowForm({ mutate() {} }), undefined);
  const form = formOf({});
  assert.equal(rows.readRowForm(form), form);
});

test("the switch reads on unless DSH holds false", () => {
  assert.equal(rows.folderPickerOn(undefined), true, "no form: the default");
  assert.equal(rows.folderPickerOn(formOf({ value: undefined })), true);
  assert.equal(rows.folderPickerOn(formOf({ value: {} })), true);
  assert.equal(rows.folderPickerOn(formOf({ value: { browseDirectoryPicker: true } })), true);
  assert.equal(rows.folderPickerOn(formOf({ value: { browseDirectoryPicker: false } })), false);
});

test("the page writes only to a ready, writable form and one change at a time", () => {
  assert.equal(rows.canWrite(formOf({}), false), true);
  assert.equal(rows.canWrite(formOf({}), true), false, "a write under way");
  assert.equal(rows.canWrite(undefined, false), false);
  assert.equal(rows.canWrite(formOf({ status: "loading" }), false), false);
  assert.equal(rows.canWrite(formOf({ writable: false }), false), false);
});

test("the write sets the one volatile field", () => {
  assert.deepEqual(rows.folderPickerOps(false), [{ op: "set", path: ["browseDirectoryPicker"], value: false }]);
  assert.deepEqual(rows.folderPickerOps(true), [{ op: "set", path: ["browseDirectoryPicker"], value: true }]);
});

test("every folder picker state has its words, and an unknown one is not shown", () => {
  for (const state of shared.FOLDER_PICKER_STATES) {
    assert.equal(rows.folderPickerStateOf({ folderPicker: state }), state);
    assert.ok(rows.folderPickerWords(state).length > 0, state);
  }
  assert.equal(rows.folderPickerStateOf({ folderPicker: "native" }), undefined);
  assert.equal(rows.folderPickerStateOf({}), undefined);
  assert.equal(rows.folderPickerStateOf(null), undefined);
  assert.match(rows.folderPickerWords("dsh"), /system dialog/);
});
