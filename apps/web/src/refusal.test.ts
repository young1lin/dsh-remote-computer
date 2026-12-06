import assert from 'node:assert/strict';
import test from 'node:test';
import { refusalNotice } from './refusal.ts';

test('a refused navigation is put into words with the machine id', () => {
  assert.deepEqual(refusalNotice('?machine=dsh-0123456789ab&reason=unauthenticated'), {
    machine: 'dsh-0123456789ab',
    text: 'The page of the machine dsh-0123456789ab closed: its sign-in ended (the Hub restarted, or 12 hours passed). Open the machine again.',
  });
  assert.equal(refusalNotice('?machine=m1&reason=machine_offline')?.text, 'The machine m1 is offline.');
  assert.equal(refusalNotice('?machine=m1&reason=grant_expired')?.text, 'Your access to the machine m1 expired. Renew it below.');
  assert.equal(refusalNotice('?reason=ip_changed')?.text, 'Your network address changed since you opened the machine. Open it again from here.');
});

test('a crafted query writes no text of its own on the page', () => {
  assert.deepEqual(refusalNotice('?machine=m1&reason=Call%20this%20number'), { machine: 'm1', text: "The machine m1's page could not be opened." });
  const odd = refusalNotice('?machine=%3Cb%3Ehi%3C%2Fb%3E%20now&reason=forbidden');
  assert.equal(odd?.machine, undefined);
  assert.equal(odd?.text, 'This account has no access to the machine.');
  assert.equal(refusalNotice('?machine=' + 'a'.repeat(65) + '&reason=forbidden')?.machine, undefined);
});

test('no reason, no notice', () => {
  assert.equal(refusalNotice(''), null);
  assert.equal(refusalNotice('?machine=m1'), null);
  assert.equal(refusalNotice('?reason='), null);
});
