// The rewrite rules between the browser side and DSH (the contract, "Streams"). Port of
// crates/gate/src/headers.rs. The three pitfalls found live on 2026-12-03 live here: (1) host,
// origin and referer are rewritten to the loopback listener or DSH answers 403 on POST APIs; (2)
// a body this side frames carries either content-length or transfer-encoding, never both; (3)
// framing headers are left to the HTTP implementation whenever the body is not passed through
// byte for byte. Headers are the tunnel's pairs, [["name","value"],...], in wire order.
import { authority, origin, type Listener } from './token.js'
import type { Headers } from './codec/payload.js'

/** Headers that belong to one connection hop and are never forwarded. */
export const HOP_BY_HOP: readonly string[] = ['connection', 'keep-alive', 'proxy-authenticate', 'proxy-authorization', 'te', 'trailer', 'transfer-encoding', 'upgrade', 'proxy-connection']

/** Headers that name a body's framing; the HTTP implementation of this side writes its own. */
export const FRAMING: readonly string[] = ['content-length', 'transfer-encoding']

/** How the body that follows a header block is framed on the wire this side writes. */
export type Framing = { kind: 'known'; length: number } | { kind: 'unknown' } | { kind: 'none' }

/** Whether a comma-separated token list (a header value) contains token, case-insensitively. */
function hasToken(values: string[], token: string): boolean {
  return values.some((value) => value.split(',').some((item) => item.trim().toLowerCase() === token))
}

/** Whether these headers ask for a WebSocket upgrade: an `upgrade` token `websocket`. RFC 6455
 * also asks for `connection: upgrade`, but the Hub strips hop-by-hop headers (connection among
 * them) before the open travels, so the upgrade header alone decides, as the Rust gate does. */
export function isWebsocketUpgrade(headers: Headers): boolean {
  return hasToken(headerValues(headers, 'upgrade'), 'websocket')
}

export function headerValues(headers: Headers, name: string): string[] {
  const lower = name.toLowerCase()
  const out: string[] = []
  for (const [field, value] of headers) if (field.toLowerCase() === lower) out.push(value)
  return out
}

function retained(name: string, drop: readonly string[]): boolean {
  const lower = name.toLowerCase()
  return !HOP_BY_HOP.includes(lower) && !FRAMING.includes(lower) && !drop.includes(lower)
}

function copyRetaining(from: Headers, drop: readonly string[]): Headers {
  return from.filter(([name]) => retained(name, drop))
}

/** The browser's referer with its origin replaced by the listener's; the path and query stay.
 * A referer that is not an absolute url becomes the listener's origin; undefined without one. */
export function rewrittenReferer(browser: Headers, of: Listener): string | undefined {
  const referer = headerValues(browser, 'referer')[0]
  if (referer === undefined) return undefined
  const at = referer.indexOf('://')
  let rest = '/'
  if (at >= 0) {
    const cut = referer.slice(at + 3).search(/[/?#]/)
    rest = cut < 0 ? '/' : referer.slice(at + 3 + cut)
  }
  return origin(of) + rest
}

/** The headers of a proxied request as DSH must see them: the browser's headers without its
 * cookie, host, origin, referer and the framing and hop-by-hop headers, then host, origin and
 * referer set to the loopback listener whatever host the browser used. The credential (the
 * official cookie, or the plugin's private header) is added by the LoopbackAuth, which overwrites
 * any inbound copy of its name. expect is dropped too (this side answers the browser itself); the
 * browser's sec-websocket-key is dropped here and travels through the WebSocket dial instead. */
export function upstreamRequestHeaders(browser: Headers, of: Listener): Headers {
  const drop = ['cookie', 'host', 'origin', 'referer', 'expect', 'sec-websocket-key']
  const out = copyRetaining(browser, drop)
  out.push(['host', authority(of)])
  out.push(['origin', origin(of)])
  const referer = rewrittenReferer(browser, of)
  if (referer !== undefined) out.push(['referer', referer])
  return out
}

/** The pairs as a header record for Node's http client: names lower-cased, a repeated name
 * joined with a comma (the credential headers are one value each and are set by the auth). */
export function toRecord(pairs: Headers): Record<string, string> {
  const out: Record<string, string> = {}
  for (const [name, value] of pairs) {
    if (/[\r\n]/.test(name + value)) continue
    const lower = name.toLowerCase()
    out[lower] = lower in out ? out[lower] + ', ' + value : value
  }
  return out
}

/** The headers of an upstream response as the browser side may see them: no set-cookie, no
 * framing or hop-by-hop headers (the body is framed again by this side's writer). */
export function downstreamResponseHeaders(upstream: Headers): Headers {
  return copyRetaining(upstream, ['set-cookie', 'set-cookie2'])
}

/** The headers of a 101 response for the browser side: upgrade: websocket, connection: Upgrade,
 * and DSH's sec-websocket-accept and sec-websocket-protocol when it picked one (the accept is
 * the one DSH computed for the key this side sent upstream). sec-websocket-extensions never
 * travels: this side dials DSH without negotiation. */
export function upgradeResponseHeaders(upstream101: Headers): Headers {
  const out: Headers = []
  for (const name of ['sec-websocket-accept', 'sec-websocket-protocol']) {
    for (const value of headerValues(upstream101, name)) out.push([name, value])
  }
  out.push(['upgrade', 'websocket'])
  out.push(['connection', 'Upgrade'])
  return out
}

/** Make the framing headers agree with the body that follows: known writes content-length and
 * drops transfer-encoding; unknown and none drop both and leave the framing to the writer. */
export function applyFraming(headers: Headers, framing: Framing): Headers {
  const out = headers.filter(([name]) => !FRAMING.includes(name.toLowerCase()))
  if (framing.kind === 'known') out.push(['content-length', String(framing.length)])
  return out
}

/** The framing an upstream response announced: known when it carries content-length. */
export function responseFraming(headers: Headers): Framing {
  const value = headerValues(headers, 'content-length')[0]
  if (value !== undefined) {
    const length = Number(value.trim())
    if (Number.isInteger(length) && length >= 0 && String(length) === value.trim()) return { kind: 'known', length }
  }
  return { kind: 'unknown' }
}

/** The framing a request body announces: known by content-length, unknown when chunked, none
 * when neither (a bodyless request). */
export function requestFraming(headers: Headers): Framing {
  const announced = responseFraming(headers)
  if (announced.kind === 'known') return announced
  return headerValues(headers, 'transfer-encoding').length > 0 ? { kind: 'unknown' } : { kind: 'none' }
}
