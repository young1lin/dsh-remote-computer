import assert from 'node:assert/strict';
import test from 'node:test';
import { translate } from './i18n/index.ts';
import { refusal as en } from './locales/en/refusal.ts';
import { refusalNotice } from './refusal.ts';

/** The notice as the machine list shows it in English. */
const words = (notice: ReturnType<typeof refusalNotice>) => (notice === null ? null : translate('en', notice.key, notice.params));

test('a refused navigation is put into words with the machine id', () => {
  const notice = refusalNotice('?machine=dsh-0123456789ab&reason=unauthenticated');
  assert.equal(notice?.machine, 'dsh-0123456789ab');
  assert.equal(notice?.key, 'refusal.unauthenticated');
  assert.deepEqual(notice?.params, { machine: 'dsh-0123456789ab' });
  assert.equal(words(notice), 'The page of the machine dsh-0123456789ab closed: its sign-in or the device\'s trust ended (the Hub restarted, or the time was up). Open the machine again.');
  assert.equal(words(refusalNotice('?machine=m1&reason=machine_offline')), 'The machine m1 is offline.');
  assert.equal(words(refusalNotice('?machine=m1&reason=grant_expired')), 'Your access to the machine m1 expired. Renew it below.');
  assert.equal(words(refusalNotice('?machine=m1&reason=proof_required')), 'Confirm it is you to open the machine m1: press Open.');
});

test('a query without a well-formed machine id gets the text that names no machine', () => {
  assert.equal(words(refusalNotice('?reason=ip_changed')), 'Your network address changed since you opened the machine. Open it again from here.');
  assert.equal(words(refusalNotice('?reason=machine_offline')), 'The machine is offline.');
  const odd = refusalNotice('?machine=%3Cb%3Ehi%3C%2Fb%3E%20now&reason=forbidden');
  assert.equal(odd?.machine, undefined);
  assert.equal(words(odd), 'This account has no access to the machine.');
  assert.equal(refusalNotice('?machine=' + 'a'.repeat(65) + '&reason=forbidden')?.machine, undefined);
});

test('the texts that name no machine take none, and a crafted reason stays a code', () => {
  const second = refusalNotice('?machine=m1&reason=second_factor_required');
  assert.equal(second?.machine, 'm1');
  assert.equal(second?.params, undefined);
  assert.equal(words(second), 'Set up a second factor on Sign-in security before opening a machine.');
  assert.equal(words(refusalNotice('?machine=m1&reason=store_unavailable')), 'The Hub could not reach its account store; try again shortly.');
  assert.equal(words(refusalNotice('?machine=m1&reason=accounts_unavailable')), 'The Hub could not reach its account store; try again shortly.');
  const crafted = refusalNotice('?machine=m1&reason=Call%20this%20number');
  assert.equal(crafted?.machine, 'm1');
  assert.equal(crafted?.key, 'refusal.unknown');
  assert.equal(words(crafted), "The machine m1's page could not be opened.");
  // A reason that happens to be the name of an inherited property is a code too.
  assert.equal(words(refusalNotice('?reason=constructor')), "The machine's page could not be opened.");
});

test('every text of the area is reached by a notice, filled in both languages', () => {
  const reasons = [
    'unauthenticated', 'ip_changed', 'bad_ticket', 'proof_required', 'access_revoked', 'grant_expired', 'forbidden', 'second_factor_required',
    'machine_offline', 'machine_busy', 'machine_timeout', 'machine_aborted', 'machine_protocol', 'store_unavailable', 'accounts_unavailable', 'unknown-code',
  ];
  const keys = new Set<string>();
  for (const reason of reasons) {
    for (const search of ['?machine=m1&reason=', '?reason=']) {
      const notice = refusalNotice(search + reason);
      assert.ok(notice !== null, reason);
      keys.add(notice.key);
      assert.equal(/\{\w+\}/.test(translate('zh', notice.key, notice.params)), false, notice.key + ' leaves a placeholder');
    }
  }
  assert.deepEqual([...keys].sort(), Object.keys(en).map((name) => 'refusal.' + name).sort());
});

test('no reason, no notice', () => {
  assert.equal(refusalNotice(''), null);
  assert.equal(refusalNotice('?machine=m1'), null);
  assert.equal(refusalNotice('?reason='), null);
});
