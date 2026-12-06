import assert from 'node:assert/strict';
import test from 'node:test';
import { detectLocale, format, hasText, isChinese, translate } from './i18n/index.ts';
import { en } from './locales/en/index.ts';
import { zh } from './locales/zh/index.ts';

const CJK = /\p{Script=Han}|\p{Script=Hiragana}|\p{Script=Katakana}|\p{Script=Hangul}/u;
const placeholders = (text: string) => (text.match(/\{\w+\}/g) ?? []).sort();

test('the two dictionaries hold the same keys, none empty, with the same placeholders', () => {
  assert.deepEqual(Object.keys(zh).sort(), Object.keys(en).sort());
  for (const key of Object.keys(en)) {
    assert.ok(en[key].length > 0, `${key} is empty in English`);
    assert.ok(zh[key].length > 0, `${key} is empty in Chinese`);
    assert.deepEqual(placeholders(zh[key]), placeholders(en[key]), `${key} fills different placeholders`);
  }
});

test('Chinese is written only in the Chinese dictionaries', () => {
  for (const [key, text] of Object.entries(en)) assert.ok(!CJK.test(text), `${key} holds Chinese in the English dictionary`);
  // The Chinese side is a translation, not a copy: at most its names and symbols equal the English text.
  const copied = Object.keys(en).filter((key) => en[key] === zh[key]);
  assert.ok(copied.length < Object.keys(en).length / 10, `unchanged texts: ${copied.join(', ')}`);
});

test('a Chinese browser gets Chinese and every other browser English', () => {
  assert.ok(isChinese(['zh-CN']));
  assert.ok(isChinese(['en-GB', 'zh-Hans-CN']));
  assert.ok(!isChinese(['en-US']));
  assert.ok(!isChinese([]));
  assert.equal(detectLocale(['zh-CN', 'en']), 'zh');
  assert.equal(detectLocale(['en-US']), 'en');
  assert.equal(detectLocale([]), 'en');
});

test('format fills the placeholders a text names and leaves the others', () => {
  assert.equal(format('{a} and {b}', { a: 1, b: 'two' }), '1 and two');
  assert.equal(format('{missing} stays', {}), '{missing} stays');
  assert.equal(format('no params'), 'no params');
});

test('translate reads the locale, then English, then the key', () => {
  assert.equal(translate('zh', 'shell.sign_out'), zh['shell.sign_out']);
  assert.equal(translate('en', 'shell.sign_out'), en['shell.sign_out']);
  assert.equal(translate('en', 'errors.locked', { minutes: 15 }), 'Locked; try again in 15 minutes');
  assert.equal(translate('zh', 'errors.locked', { minutes: 15 }), zh['errors.locked'].replace('{minutes}', '15'));
  assert.ok(hasText('shell.sign_out'));
  assert.ok(!hasText('shell.nope'));
  assert.equal(translate('en', 'shell.nope' as never), 'shell.nope');
});
