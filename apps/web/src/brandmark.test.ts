import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { DARK_ATTRIBUTE } from './theme.ts';

const read = (path: string) => readFileSync(new URL(path, import.meta.url), 'utf8');

test('the shell draws the favicon: every path and rectangle of the SVG file, unchanged', () => {
  const svg = read('../public/favicon.svg');
  const mark = read('./Brandmark.tsx');
  const paths = [...svg.matchAll(/ d="([^"]+)"/g)].map((match) => match[1]);
  assert.ok(paths.length >= 4, 'the SVG file holds the stand and the whale');
  for (const d of paths) assert.ok(mark.includes(`d="${d}"`), `a path of the drawing differs from the SVG file: ${d.slice(0, 40)}`);
  assert.equal([...mark.matchAll(/ d="/g)].length, paths.length, 'the component holds a path the SVG file has not');
  for (const rect of svg.matchAll(/<rect [^>]*\/>/g)) {
    const attributes = rect[0].replace(/ class="[^"]*"/, '').replace('<rect ', '').replace(' />', '');
    assert.ok(new RegExp(`<rect className="(?:ink|paper)" ${attributes.replace(/\./g, '\\.')} />`).test(mark), `a rectangle of the drawing differs: ${attributes}`);
  }
  assert.ok(mark.includes(`transform="${/<g transform="([^"]+)"/.exec(svg)?.[1]}"`), 'the whale sits elsewhere than in the SVG file');
  assert.ok(mark.includes('viewBox="0 0 32 32"'), 'the grid of the drawing');
});

test('the mark is the shell\'s wordmark, colored by the theme and not by a tile', () => {
  const shell = read('./Shell.tsx');
  const styles = read('./styles.css');
  assert.ok(shell.includes('<Brandmark />'), 'the wordmark does not draw the mark');
  assert.ok(!shell.includes('>DSH</span>'), 'the wordmark still spells DSH');
  assert.ok(/\.shell \.brandmark \{[^}]*--mark-paper: var\(--dsw-static-neutral-bluish-00\)/.test(styles), 'the light drawing is not bound');
  assert.ok(styles.includes(`body[${DARK_ATTRIBUTE}] .shell .brandmark {`), 'the dark rule is not bound to the theme attribute');
  assert.ok(!/\.shell \.brandmark \{[^}]*background:/.test(styles), 'the mark still sits on a tile');
});
