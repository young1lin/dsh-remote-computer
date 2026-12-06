import assert from 'node:assert/strict';
import test from 'node:test';
import { registerLink } from './register-link.ts';

test('a whole link carries an account and an invitation, in either order', () => {
  assert.deepEqual(registerLink('#invitation=t0k3n&account=lead'), { account: 'lead', invitation: 't0k3n', whole: true });
  assert.deepEqual(registerLink('#account=lead&invitation=t0k3n'), { account: 'lead', invitation: 't0k3n', whole: true });
  // A value is decoded as an address decodes its query.
  assert.deepEqual(registerLink('#invitation=a%2Fb&account=lead'), { account: 'lead', invitation: 'a/b', whole: true });
});

test('a link without both is not a whole one; what there is fills the form', () => {
  assert.deepEqual(registerLink(''), { account: '', invitation: '', whole: false });
  assert.deepEqual(registerLink('#account=lead'), { account: 'lead', invitation: '', whole: false });
  assert.deepEqual(registerLink('#invitation=t0k3n'), { account: '', invitation: 't0k3n', whole: false });
  // An empty value is a missing one.
  assert.deepEqual(registerLink('#invitation=&account=lead'), { account: 'lead', invitation: '', whole: false });
  assert.deepEqual(registerLink('#invitation=t0k3n&account='), { account: '', invitation: 't0k3n', whole: false });
  // Another fragment is no link at all.
  assert.deepEqual(registerLink('#section-2'), { account: '', invitation: '', whole: false });
});
