#!/usr/bin/env node
// check-english - the repository's own files are English only (docs, code, comments, UI copy).
//
//   node scripts/check-english.mjs [root-dir]
//
// Flags every CJK line (Han, Hiragana, Katakana, Hangul). Not scanned: dependencies, build output,
// local state and git worktrees.
// Two kinds of exception:
// - A translation dictionary (the owner asked for Chinese beside English in the two frontends, 2026-12-06):
//   a file under a `locales` or `locale` directory that is the Chinese dictionary itself (`locales/zh.ts`,
//   `locale/zh.json`) or lives in its `zh` folder (`locales/zh/<area>.ts`). Nothing else under the sun holds
//   Chinese: an English dictionary, a page, a document or a test is flagged like any other file.
// - A deliberate one-line exception (a verbatim owner decision, a checker's own fixture) carries the marker
// `cjk-ok` on the same line, with its reason: `<!-- cjk-ok: owner decision, verbatim -->` in Markdown,
// `# cjk-ok: fixture` in code.
// Exit 0 when nothing is flagged, 1 otherwise. `--self-test` checks the dictionary rule on made-up paths.
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = resolve(process.argv[2] ?? join(dirname(fileURLToPath(import.meta.url)), '..'))
const SKIPPED_DIRS = new Set(['node_modules', '.local', 'target', 'dist', 'build', '.git', 'test-results', 'playwright-report', '.dart_tool', '.local-vectors', 'worktrees', '__pycache__', '.venv'])
const SKIPPED_FILES = new Set(['package-lock.json', 'pnpm-lock.yaml', 'Cargo.lock'])
const TEXT_FILE = /\.(md|mjs|cjs|js|jsx|ts|tsx|rs|json|ps1|psm1|sh|toml|yml|yaml|html|css|dart|proto|txt|svg|py)$/i
const CJK = /\p{Script=Han}|\p{Script=Hiragana}|\p{Script=Katakana}|\p{Script=Hangul}/u
const progressDir = join(root, 'docs', 'progress').toLowerCase() + '\\'

/** Whether a file path (the checker's own separators) names a Chinese translation dictionary. */
const isDictionary = (file) => /[\\/]locales?[\\/](zh(?:[-.][\w-]*)?\.(ts|json)|zh[\\/][\w.-]+\.ts)$/i.test(file)

if (process.argv.includes('--self-test')) {
  const yes = ['apps/web/src/locales/zh/shell.ts', 'packages/dsh-plugin/src/client/locale/zh.ts', 'packages/x/locale/zh-CN.json', 'src\\locales\\zh\\a.ts']
  const no = ['apps/web/src/locales/en/shell.ts', 'apps/web/src/locales/zh/README.md', 'docs/zh.md', 'src/pages/zh.tsx', 'src/locales/index.ts', 'src/locale/en.json']
  const wrong = [...yes.filter((file) => !isDictionary(file)).map((file) => 'not a dictionary: ' + file), ...no.filter(isDictionary).map((file) => 'taken for a dictionary: ' + file)]
  console.log(wrong.length ? wrong.join('\n') : 'check-english: the dictionary rule holds on its samples')
  process.exit(wrong.length ? 1 : 0)
}

const walk = (dir, out) => {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name)
    if (entry.isDirectory()) {
      if (!SKIPPED_DIRS.has(entry.name)) walk(full, out)
    } else if (TEXT_FILE.test(entry.name) && !SKIPPED_FILES.has(entry.name) && !full.toLowerCase().startsWith(progressDir)) out.push(full)
  }
  return out
}

const files = walk(root, []).filter((file) => !isDictionary(relative(root, file)))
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
