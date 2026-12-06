import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { DARK_ATTRIBUTE, THEME_STORAGE_KEY, isDark, storedTheme, systemTheme, themeOf } from './theme.ts';

test('the theme in effect is the choice, else the system preference', () => {
  assert.equal(themeOf('dark', false), 'dark');
  assert.equal(themeOf('light', true), 'light');
  assert.equal(themeOf(null, true), 'dark');
  assert.equal(themeOf(null, false), 'light');
  assert.deepEqual([systemTheme(true), systemTheme(false)], ['dark', 'light']);
  assert.deepEqual([isDark('dark'), isDark('light')], [true, false]);
});

test('a stored choice is read back; anything else, or a storage that refuses, is no choice', () => {
  const storage = (value: string | null) => ({ getItem: (key: string) => (key === THEME_STORAGE_KEY ? value : null) });
  assert.equal(storedTheme(storage('dark')), 'dark');
  assert.equal(storedTheme(storage('light')), 'light');
  assert.equal(storedTheme(storage('Blue')), null);
  assert.equal(storedTheme(null), null);
  assert.equal(storedTheme({ getItem: () => { throw new Error('refused'); } }), null);
});

test('the pre-paint script and the store read the same entry and set the same attribute', () => {
  const script = readFileSync(new URL('../public/assets/theme-init.js', import.meta.url), 'utf8');
  assert.ok(script.includes(`'${THEME_STORAGE_KEY}'`), 'the script reads another storage entry');
  assert.ok(script.includes(`'${DARK_ATTRIBUTE}'`), 'the script sets another attribute');
  // It stays a plain blocking script: module syntax would let the browser paint first.
  assert.ok(!/^\s*(import|export)\b/m.test(script));
});
