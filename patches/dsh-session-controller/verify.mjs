// Verify the installed session-controller carries the patch — the real artifact the Host serves the
// browser. Usage: node verify.mjs [path-to-dsh-api-session-controller]. Each file's sha256 must equal
// the patched hash, and the bundle the browser receives must carry the two windows and the byte budget.
import fs from 'node:fs'
import path from 'node:path'
import crypto from 'node:crypto'
const here = path.dirname(new URL(import.meta.url).pathname.replace(/^\//, ''))
const manifest = JSON.parse(fs.readFileSync(path.join(here, 'manifest.json'), 'utf8'))
const PKG = process.argv[2] ?? path.join(process.env.APPDATA ?? '', 'npm', 'node_modules', '@deepseek-ai', 'dsh', 'node_modules', '@deepseek-ai', 'dsh-api-session-controller')
const sha = (b) => crypto.createHash('sha256').update(b).digest('hex')
let ok = true
for (const entry of manifest.files) {
  const patched = sha(fs.readFileSync(path.join(PKG, entry.file))) === entry.patchedSha256
  console.log((patched ? 'PATCHED      ' : 'NOT PATCHED  ') + entry.file)
  if (!patched) ok = false
}
const client = fs.readFileSync(path.join(PKG, 'lib/client.js'), 'utf8')
const index = fs.readFileSync(path.join(PKG, 'lib/index.js'), 'utf8')
const markers = [
  ['client first-open window maxMessages:8', client.includes('maxMessages:8,turnWindow')],
  ['client first-open turnWindow minTurns:1', client.includes('minTurns:1')],
  ['client load-earlier window maxMessages:500', client.includes('maxMessages:500,turnWind')],
  ['client load-earlier turnWindow minTurns:2', client.includes('minTurns:2')],
  ['server 1 MiB soft byte budget', index.includes('DEFAULT_MAX_PAGE_BYTES = 1024 * 1024')],
]
for (const [name, pass] of markers) { console.log((pass ? 'OK       ' : 'MISSING  ') + name); if (!pass) ok = false }
console.log(ok ? 'VERIFIED: the installed artifact carries the patch.' : 'FAILED: the artifact is not fully patched.')
process.exit(ok ? 0 : 1)