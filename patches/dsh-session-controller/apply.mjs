// Apply the history first-screen + byte-budget patch to a clean DSH install of the pinned version.
// Usage: node apply.mjs [path-to-dsh-api-session-controller]
// Gates on the package version, then per file a three-way check: original -> apply the patched copy;
// already patched -> skip; anything else -> refuse (content drift needs manual review). A DSH upgrade
// wipes the patch; re-run this against the fresh install of the same version.
import fs from 'node:fs'
import path from 'node:path'
import crypto from 'node:crypto'
import { execFileSync } from 'node:child_process'
const here = path.dirname(new URL(import.meta.url).pathname.replace(/^\//, ''))
const manifest = JSON.parse(fs.readFileSync(path.join(here, 'manifest.json'), 'utf8'))
const PKG = process.argv[2] ?? path.join(process.env.APPDATA ?? '', 'npm', 'node_modules', '@deepseek-ai', 'dsh', 'node_modules', '@deepseek-ai', 'dsh-api-session-controller')
const sha = (b) => crypto.createHash('sha256').update(b).digest('hex')
const pkg = JSON.parse(fs.readFileSync(path.join(PKG, 'package.json'), 'utf8'))
if (pkg.name !== manifest.package || pkg.version !== manifest.packageVersion) {
  console.error(`REFUSE: ${pkg.name}@${pkg.version} is not ${manifest.package}@${manifest.packageVersion}; this patch is version-pinned.`)
  process.exit(1)
}
let applied = 0, skipped = 0
for (const entry of manifest.files) {
  const target = path.join(PKG, entry.file)
  const h = sha(fs.readFileSync(target))
  if (h === entry.patchedSha256) { console.log('skip (already patched):', entry.file); skipped++; continue }
  if (h !== entry.originalSha256) { console.error('REFUSE (content drift, review manually):', entry.file); process.exit(1) }
  fs.writeFileSync(target, fs.readFileSync(path.join(here, 'files', entry.file)))
  console.log('applied:', entry.file); applied++
}
for (const f of ['lib/types/history.js', 'lib/index.js', 'lib/client.js']) execFileSync(process.execPath, ['--check', path.join(PKG, f)], { stdio: 'pipe' })
console.log(`done: ${applied} applied, ${skipped} skipped; syntax OK. Restart the DSH host to load it.`)