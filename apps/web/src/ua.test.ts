import assert from 'node:assert/strict';
import test from 'node:test';
import { describeClient } from './ua.ts';

test('a User-Agent reads as the browser and the system the reader knows', () => {
  const edge = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.2903.86';
  assert.equal(describeClient(edge), 'Edge 131 · Windows');
  const iphone = 'Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1';
  assert.equal(describeClient(iphone), 'Safari 17 · iOS');
  const android = 'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.6778.135 Mobile Safari/537.36';
  assert.equal(describeClient(android), 'Chrome 131 · Android');
  const mac = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36';
  assert.equal(describeClient(mac), 'Chrome 131 · macOS');
  const firefox = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0';
  assert.equal(describeClient(firefox), 'Firefox 133 · Windows');
  // An automation browser (seen in the live check of 2026-12-16): HeadlessChrome names no Chrome token.
  const headless = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/158.0.0.0 Safari/537.36';
  assert.equal(describeClient(headless), 'Headless Chrome 158 · Windows');
});

test('a part the rules do not know is left out, and a string they do not know at all stays itself', () => {
  assert.equal(describeClient('SomethingHomegrown/3 (Windows NT 10.0)'), 'Windows');
  assert.equal(describeClient('curl/8.5.0'), 'curl/8.5.0');
  // A Safari token with no Version token is no version to show: the name alone.
  assert.equal(describeClient('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Safari/537.36'), 'Safari · Windows');
  assert.equal(describeClient('x'.repeat(200)), 'x'.repeat(80));
  assert.equal(describeClient(null), '');
  assert.equal(describeClient(undefined), '');
});
