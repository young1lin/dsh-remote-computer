import assert from 'node:assert/strict';
import test from 'node:test';
import { proofGuard } from './proof-guard.ts';

test('a proof on its way keeps the dialog open, and one at a time is sent', () => {
  const guard = proofGuard();
  assert.equal(guard.mayClose(), true, 'nothing on its way: Escape closes');
  assert.equal(guard.begin(), true);
  assert.equal(guard.mayClose(), false, 'Escape waits for the answer');
  assert.equal(guard.begin(), false, 'a second proof waits too');
  guard.fail();
  assert.equal(guard.mayClose(), true, 'a refused proof lets the dialog close');
  assert.equal(guard.begin(), true);
  assert.equal(guard.settle(), true, 'the dialog is still there: the caller acts');
  assert.equal(guard.mayClose(), true);
});

test('an answer that arrives after the dialog is gone acts on nothing', () => {
  const guard = proofGuard();
  assert.equal(guard.begin(), true);
  guard.closed();
  assert.equal(guard.settle(), false, 'the cancelled action does not run');
  assert.equal(guard.begin(), false, 'a gone dialog starts no proof');
  guard.opened();
  assert.equal(guard.begin(), true, 'a reopened dialog proves again');
});
