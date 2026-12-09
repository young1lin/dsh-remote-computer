import { test } from 'node:test';
import assert from 'node:assert/strict';
import { storedOpenMode, effectiveOpenMode, choiceOutcome, OPEN_MODE_STORAGE_KEY } from './open-mode.ts';

function storageOf(value: string | null): Pick<Storage, 'getItem'> {
  return { getItem: (key: string) => (key === OPEN_MODE_STORAGE_KEY ? value : null) };
}

test('storedOpenMode reads the two known values and nothing else', () => {
  assert.equal(storedOpenMode(storageOf('same-tab')), 'same-tab');
  assert.equal(storedOpenMode(storageOf('new-tab')), 'new-tab');
  assert.equal(storedOpenMode(storageOf('window')), null);
  assert.equal(storedOpenMode(storageOf('')), null);
  assert.equal(storedOpenMode(storageOf(null)), null);
  assert.equal(storedOpenMode(null), null);
});

test('storedOpenMode answers null when the storage refuses', () => {
  const refusing: Pick<Storage, 'getItem'> = { getItem: () => { throw new Error('denied'); } };
  assert.equal(storedOpenMode(refusing), null);
});

test('the effective default stays this tab', () => {
  assert.equal(effectiveOpenMode(null), 'same-tab');
  assert.equal(effectiveOpenMode('new-tab'), 'new-tab');
  assert.equal(effectiveOpenMode('same-tab'), 'same-tab');
});

test('a remembered choice persists, an unremembered one serves a single open', () => {
  assert.deepEqual(choiceOutcome('new-tab', true), { mode: 'new-tab', persist: 'new-tab' });
  assert.deepEqual(choiceOutcome('new-tab', false), { mode: 'new-tab', persist: null });
  assert.deepEqual(choiceOutcome('same-tab', true), { mode: 'same-tab', persist: 'same-tab' });
});
