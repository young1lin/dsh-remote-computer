#!/usr/bin/env node
// check-doc-links - every local link in the repository's Markdown files must resolve.
//
//   node scripts/check-doc-links.mjs [root-dir]
//
// A link resolves when its target file (or directory) exists, relative to the Markdown file (a source
// under a drc-document `_src/` directory resolves against its output directory, the parent); for
// `file.md#anchor` and bare `#anchor` links the heading must exist under GitHub's slug rule
// (or an explicit <a id="..."> / <a name="......">). Code fences and inline code spans are skipped,
// and so is a target's query string (?mode=...). External links (http:, https:, mailto:) are not
// checked. Not scanned: .agents/skills/drc-document/templates/examples, the drc-document builder's
// templates, whose links point at outputs the builder generates. Exit 0 when every link resolves,
// 1 when one does not.
import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs'
import { dirname, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = resolve(process.argv[2] ?? join(dirname(fileURLToPath(import.meta.url)), '..'))
const SKIPPED_DIRS = new Set(['node_modules', '.local', 'target', 'dist', 'build', '.git', 'test-results', 'playwright-report', '.dart_tool', '.local-vectors', 'worktrees'])
const templateExamples = join(root, '.agents', 'skills', 'drc-document', 'templates', 'examples') + sep
const slugCache = new Map()

/** GitHub-style heading slugs and explicit anchors of one Markdown file. */
const anchorsOf = (file) => {
  let set = slugCache.get(file)
  if (set) return set
  set = new Set()
  let fence = null
  for (const line of readFileSync(file, 'utf8').split(/\r?\n/)) {
    const marker = line.match(/^\s*(`{3,}|~{3,})/)
    if (marker) {
      if (!fence) fence = marker[1][0]
      else if (marker[1][0] === fence) fence = null
      continue
    }
    if (fence) continue
    const heading = line.match(/^\s{0,3}#{1,6}\s+(.*?)\s*#*\s*$/)
    if (heading) {
      const text = heading[1].replace(/\[([^\]]*)\]\([^)]*\)/g, '$1').replace(/<[^>]+>/g, '').toLowerCase()
      set.add(text.replace(/[^\p{L}\p{N}\s_-]/gu, '').trim().replace(/\s+/g, '-'))
    }
    for (const explicit of line.matchAll(/<a\s+(?:id|name)="([^"]+)"/g)) set.add(explicit[1].toLowerCase())
  }
  slugCache.set(file, set)
  return set
}

const walk = (dir, out) => {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (!SKIPPED_DIRS.has(entry.name)) walk(join(dir, entry.name), out)
    } else if (/\.md$/i.test(entry.name) && !(join(dir, entry.name) + sep).startsWith(templateExamples)) out.push(join(dir, entry.name))
  }
  return out
}

const files = walk(root, [])
let linksChecked = 0
const broken = []
for (const file of files) {
  const text = readFileSync(file, 'utf8')
  let fence = null
  text.split(/\r?\n/).forEach((line, index) => {
    const marker = line.match(/^\s*(`{3,}|~{3,})/)
    if (marker) {
      if (!fence) fence = marker[1][0]
      else if (marker[1][0] === fence) fence = null
      return
    }
    if (fence) return
    const prose = line.replace(/(`+).*?\1/g, '')
    for (const match of prose.matchAll(/\]\(\s*(<[^>]+>|[^)\s]+)(?:\s+(?:"[^"]*"|'[^']*'))?\s*\)/g)) {
      let target = match[1].replace(/^<|>$/g, '')
      if (/^(https?:|mailto:|data:)/i.test(target)) continue
      linksChecked += 1
      const hash = target.indexOf('#')
      const pathPart = (hash >= 0 ? target.slice(0, hash) : target).replace(/\?.*$/, '')
      const anchor = hash >= 0 ? decodeURIComponent(target.slice(hash + 1)) : ''
      const where = relative(root, file) + ':' + (index + 1)
      if (!pathPart) {
        if (anchor && !anchorsOf(file).has(anchor.toLowerCase())) broken.push(where + ' #' + anchor + ' (no such heading in the file)')
        continue
      }
      const decoded = decodeURIComponent(pathPart).replace(/\/$/, '')
      // A drc-document source under `_src/` names its links from the output directory (the compiled
      // HTML sits beside `_src/`), so those links resolve against the parent of `_src`.
      const base = dirname(file).split(sep).pop() === '_src' ? dirname(dirname(file)) : dirname(file)
      const resolved = resolve(base, decoded)
      if (!existsSync(resolved)) {
        broken.push(where + ' ' + target + ' (missing ' + relative(root, resolved) + ')')
        continue
      }
      if (anchor && statSync(resolved).isFile() && /\.md$/i.test(resolved) && !anchorsOf(resolved).has(anchor.toLowerCase())) {
        broken.push(where + ' ' + target + ' (no such heading in ' + relative(root, resolved) + ')')
      }
    }
  })
}

console.log(files.length + ' Markdown files, ' + linksChecked + ' local links, ' + broken.length + ' broken')
for (const line of broken) console.log('  ' + line)
process.exit(broken.length ? 1 : 0)
