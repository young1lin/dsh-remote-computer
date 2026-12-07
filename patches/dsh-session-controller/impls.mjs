import fs from 'node:fs'
import path from 'node:path'
import assert from 'node:assert/strict'
import { pathToFileURL } from 'node:url'

const here = path.dirname(new URL(import.meta.url).pathname.replace(/^\//, ''))
export const PKG = process.env.DSH_PKG ?? path.join(process.env.APPDATA ?? '', 'npm', 'node_modules', '@deepseek-ai', 'dsh', 'node_modules', '@deepseek-ai', 'dsh-api-session-controller')
export const NM = path.dirname(PKG)

const session = await import(pathToFileURL(path.join(NM, 'dsh-session/lib/index.js')).href)
export const SessionLogOffset = session.SessionLogOffset
export const isAppendSurfaceEvent = session.isAppendSurfaceEvent

const hist = await import(pathToFileURL(path.join(PKG, 'lib/types/history.js')).href)
export const paginateModule = hist.paginate
export const DEFAULT_MAX_PAGE_BYTES = hist.DEFAULT_MAX_PAGE_BYTES

export function extractFunction(text, name) {
  const start = text.indexOf('function ' + name + '(')
  assert.ok(start >= 0, 'function not found: ' + name)
  const i = text.indexOf('{', start)
  let depth = 0
  for (let j = i; j < text.length; j++) {
    const c = text[j]
    if (c === '{') depth++
    else if (c === '}') { depth--; if (depth === 0) return text.slice(start, j + 1) }
  }
  throw new Error('unbalanced braces for ' + name)
}

const MT = 'const MESSAGE_TYPES$1 = new Set(["user/message", "assistant/message"]);'
function build(text, withBudget) {
  let pre = MT
  if (withBudget) pre += '\nconst DEFAULT_MAX_PAGE_BYTES = 1024 * 1024;\nconst WIRE_UTF8 = new TextEncoder();\n' + extractFunction(text, 'wireByteLength')
  const fn = extractFunction(text, 'paginate')
  return new Function('SessionLogOffset', 'isAppendSurfaceEvent', pre + '\n' + fn + '\nreturn paginate;')(SessionLogOffset, isAppendSurfaceEvent)
}
export const paginateBundle = build(fs.readFileSync(path.join(PKG, 'lib/index.js'), 'utf8'), true)
export const paginateOld = build(fs.readFileSync(path.join(here, 'reference', 'original-lib-index.js'), 'utf8'), false)

const enc = new TextEncoder()
export const bytesOf = v => enc.encode(JSON.stringify(v)).length
export const pageBytes = evs => evs.reduce((s, e) => s + bytesOf(e), 0)
export const CLIENT_OPTIONS = { maxMessages: 500, turnWindow: { minMessages: 50, minTurns: 2 } }