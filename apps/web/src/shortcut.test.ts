import assert from 'node:assert/strict';
import test from 'node:test';
import { chordAction, isSidebarShortcut, shortcutHint, shortcutKeys, type ChordEvent } from './shortcut.ts';

const win = (over: Partial<ChordEvent> = {}, platform = 'Win32') =>
  isSidebarShortcut({ code: 'KeyB', ctrlKey: true, altKey: true, shiftKey: false, metaKey: false, repeat: false, defaultPrevented: false, ...over }, platform);

test('Ctrl+Alt+B on Windows and Linux is the chord; Cmd+Alt+B is it on macOS', () => {
  assert.equal(win(), true);
  assert.equal(win({}, 'Linux x86_64'), true);
  assert.equal(win({ ctrlKey: false, metaKey: true }, 'MacIntel'), true);
  // The other platform's primary modifier is no chord, and neither is both.
  assert.equal(win({ ctrlKey: false, metaKey: true }), false);
  assert.equal(win({}, 'MacIntel'), false);
  assert.equal(win({ metaKey: true }), false);
});

test('another key, or a modifier missing or added, is no chord', () => {
  assert.equal(win({ code: 'KeyC' }), false);
  assert.equal(win({ code: 'KeyN', altKey: false }), false);
  assert.equal(win({ altKey: false }), false);
  assert.equal(win({ ctrlKey: false }), false);
  assert.equal(win({ shiftKey: true }), false);
});

test('what DSH guards is not the chord: handled already, repeating, composing, AltGr', () => {
  assert.equal(win({ defaultPrevented: true }), false);
  assert.equal(win({ repeat: true }), false);
  assert.equal(win({ isComposing: true }), false);
  assert.equal(win({ getModifierState: (key) => key === 'AltGraph' }), false);
  assert.equal(win({ getModifierState: () => false }), true);
  assert.equal(win({ isComposing: false }), true);
});

test('the chord passes while any modal besides the drawer is open, so a nested dialog is never orphaned', () => {
  const base = { mobile: true, collapsed: false, drawerOpen: true, otherModalOpen: false };
  // The regression: the drawer open with the settings dialog nested in it must pass, not close the drawer.
  assert.equal(chordAction({ ...base, otherModalOpen: true }), 'pass');
  assert.equal(chordAction({ ...base, mobile: false, otherModalOpen: true }), 'pass');
  assert.equal(chordAction({ ...base, drawerOpen: false, otherModalOpen: true }), 'pass');
});

test('with no other modal the chord toggles the desktop rail and opens or closes the drawer', () => {
  assert.equal(chordAction({ mobile: false, collapsed: false, drawerOpen: false, otherModalOpen: false }), 'collapse');
  assert.equal(chordAction({ mobile: false, collapsed: true, drawerOpen: false, otherModalOpen: false }), 'expand');
  assert.equal(chordAction({ mobile: true, collapsed: false, drawerOpen: false, otherModalOpen: false }), 'open-drawer');
  assert.equal(chordAction({ mobile: true, collapsed: false, drawerOpen: true, otherModalOpen: false }), 'close-drawer');
});

test('the attribute and the hint spell the chord of their platform', () => {
  assert.deepEqual([shortcutKeys('Win32'), shortcutKeys('Linux x86_64'), shortcutKeys('MacIntel')], ['Control+Alt+B', 'Control+Alt+B', 'Meta+Alt+B']);
  assert.deepEqual([shortcutHint('Win32'), shortcutHint('MacIntel')], ['Ctrl+Alt+B', 'Cmd+Alt+B']);
});
