//!/usr/bin/env node
// No private or machine-local data in tracked files (AGENTS.md, Code Boundaries). The committed rules
// are high-confidence structural patterns that embed NO real private literal and do not flag synthetic
// test/documentation data. Specific known-private literals (server IP, scratch names, personal name,
// real database URLs) are read at runtime from the git-ignored .local/private-literals.txt, one per
// line, and are NEVER committed. Exits 1 on any hit; --self-test proves catch/pass behaviour.
import { execFileSync } from 'node:child_process';
import { readFileSync, existsSync } from 'node:fs';
import { join } from 'node:path';

const repo = process.cwd();
const SELF = 'scripts/check-no-private.mjs';
// Files that legitimately contain private-looking patterns as DETECTION rules (this check, the publish
// CI's bundle privacy guard), not as leaked data.
const EXEMPT = new Set([SELF, '.github/workflows/publish.yml']);
const RULES = [
  { re: /\/home\/[^<\s/]/, why: 'home-directory path (use <home>)' },
  { re: /C:\\Users\\[^<\s]/, why: 'Windows user path (use <windows-user>)' },
  { re: /\/mnt\/c\/(?!Users\/<)[A-Za-z]/, why: 'local WSL project path (use <repo>)' },
  { re: /:5434\b|:15432\b/, why: 'local-only scratch port' },
  { re: /postgres:\/\/drc@/, why: 'passwordless scratch database URL (use <scratch-pg-url>)' },
];

function extraLiterals() {
  const p = join(repo, '.local', 'private-literals.txt');
  if (!existsSync(p)) return [];
  return readFileSync(p, 'utf8').split(/\r?\n/).map((s) => s.trim()).filter(Boolean);
}

function scanText(rel, text, literals) {
  const hits = [];
  text.split(/\r?\n/).forEach((line, i) => {
    for (const r of RULES) if (r.re.test(line)) hits.push({ rel, n: i + 1, why: r.why, line: line.trim().slice(0, 120) });
    for (const lit of literals) if (line.includes(lit)) hits.push({ rel, n: i + 1, why: 'known-private literal', line: line.trim().slice(0, 120) });
  });
  return hits;
}

function selfTest() {
  const priv = scanText('docs/x.md', '/home/testuser/x :5434 postgres://drc@h/db', []);
  const clean = scanText('docs/x.md', '<home>/x :5432 postgres://drc:drc@127.0.0.1:5432/drc', []);
  const lit = scanText('docs/x.md', 'see 203.0.113.7', ['203.0.113.7']);
  const ok = priv.length === 3 && clean.length === 0 && lit.length === 1;
  console.log(ok ? 'check-no-private self-test: PASS' : 'check-no-private self-test: FAIL');
  if (!ok) { console.log(JSON.stringify({ priv, clean, lit })); process.exit(1); }
}

if (process.argv.includes('--self-test')) { selfTest(); process.exit(0); }

const files = execFileSync('git', ['ls-files'], { cwd: repo, encoding: 'utf8' }).split(/\r?\n/).filter(Boolean);
const literals = extraLiterals();
const hits = [];
for (const rel of files) {
  if (EXEMPT.has(rel)) continue;
  let text;
  try { text = readFileSync(join(repo, rel), 'utf8'); } catch { continue; }
  if (text.includes('\u0000')) continue;
  hits.push(...scanText(rel, text, literals));
}
if (hits.length) {
  console.error('check-no-private: ' + hits.length + ' private-data hit(s):');
  for (const h of hits.slice(0, 50)) console.error('  ' + h.rel + ':' + h.n + ' [' + h.why + '] ' + h.line);
  process.exit(1);
}
console.log('check-no-private: clean (' + files.length + ' tracked files, ' + literals.length + ' runtime literals)');