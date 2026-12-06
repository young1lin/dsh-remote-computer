#!/usr/bin/env node
// check-english - the repository's own files are English only (docs, code, comments, UI copy).
//
//   node scripts/check-english.mjs [root-dir]
//
// Flags every CJK line (Han, Hiragana, Katakana, Hangul). Not scanned: dependencies, build output,
// local state and git worktrees.
// A deliberate exception (a verbatim owner decision, a checker's own fixture) carries the marker
// `cjk-ok` on the same line, with its reason: `<!-- cjk-ok: owner decision, verbatim -->` in Markdown,
// `# cjk-ok: fixture` in code. Exit 0 when nothing is flagged, 1 otherwise.
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = resolve(process.argv[2] ?? join(dirname(fileURLToPath(import.meta.url)), '..'))
const SKIPPED_DIRS = new Set(['node_modules', '.local', 'target', 'dist', 'build', '.git', 'test-results', 'playwright-report', '.dart_tool', '.local-vectors', 'worktrees', '__pycache__', '.venv'])
const SKIPPED_FILES = new Set(['package-lock.json', 'pnpm-lock.yaml', 'Cargo.lock'])
const TEXT_FILE = /\.(md|mjs|cjs|js|jsx|ts|tsx|rs|json|ps1|psm1|sh|toml|yml|yaml|html|css|dart|proto|txt|svg|py)$/i
const CJK = /\p{Script=Han}|\p{Script=Hiragana}|\p{Script=Katakana}|\p{Script=Hangul}/u
const progressDir = join(root, 'docs', 'progress').toLowerCase() + '\\'

const walk = (dir, out) => {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name)
    if (entry.isDirectory()) {
      if (!SKIPPED_DIRS.has(entry.name)) walk(full, out)
    } else if (TEXT_FILE.test(entry.name) && !SKIPPED_FILES.has(entry.name) && !full.toLowerCase().startsWith(progressDir)) out.push(full)
  }
  return out
}

const files = walk(root, [])
const flagged = []
for (const file of files) {
  if (statSync(file).size > 2 * 1024 * 1024) continue
  readFileSync(file, 'utf8').split(/\r?\n/).forEach((line, index) => {
    if (CJK.test(line) && !line.includes('cjk-ok')) flagged.push(relative(root, file) + ':' + (index + 1) + ': ' + line.trim().slice(0, 100))
  })
}

console.log(files.length + ' files scanned, ' + flagged.length + ' lines with CJK text')
for (const line of flagged) console.log('  ' + line)
process.exit(flagged.length ? 1 : 0)
