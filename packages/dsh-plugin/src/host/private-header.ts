import { randomBytes, timingSafeEqual } from 'node:crypto'
import { GATE_HEADER } from '../shared/status.js'
import type { AuthenticationProvider, ConnectionTrustRequest, PeerScope } from './dsh-types.js'

/** The gate's credential: 32 random bytes as hex, new for every Host process, never written anywhere. */
export function newHeaderSecret(): string {
  return randomBytes(32).toString('hex')
}

/**
 * The one value of a header, from either carrier: a Fetch Headers, or a record whose names
 * may keep their case (a repeated header is a list and joins with ", "). undefined when absent.
 */
export function headerValue(headers: ConnectionTrustRequest['headers'], name: string): string | undefined {
  const lower = name.toLowerCase()
  if (typeof (headers as Headers).get === 'function') {
    const value = (headers as Headers).get(lower)
    return value === null ? undefined : value
  }
  const record = headers as Readonly<Record<string, string | readonly string[] | undefined>>
  const text = (value: string | readonly string[]): string => (typeof value === 'string' ? value : value.join(', '))
  let found: string | undefined
  for (const key of Object.keys(record)) {
    if (key.toLowerCase() !== lower) continue
    const value = record[key]
    if (value === undefined) continue
    found = found === undefined ? text(value) : found + ', ' + text(value)
  }
  return found
}

/** Equality that does not leak the position of the first difference; a length mismatch is an answer, not a timing. */
export function secretEquals(candidate: string, secret: string): boolean {
  const a = Buffer.from(candidate, 'utf8')
  const b = Buffer.from(secret, 'utf8')
  if (a.length !== b.length) {
    timingSafeEqual(b, b)
    return false
  }
  return timingSafeEqual(a, b)
}

export interface HeaderProviderOptions {
  /** The value the gate sends; the one this provider answers. */
  secret: string
  /** Makes the owner Peer the admitted requests speak for; called once, on the first match. */
  createPeer: () => PeerScope
  /** The header name (the gate's private header by default). */
  headerName?: string
}

/** The authentication provider of the gate's loopback requests, and the Peer it hands out. */
export interface HeaderProvider extends AuthenticationProvider {
  /** The Peer minted so far (undefined before the first match). */
  peer(): PeerScope | undefined
}

/**
 * The official path a plugin takes to authenticate a request it owns: registered with
 * ctx.connection.authentication, asked after the built-in cookie provider. A request that
 * carries the private header with this process's value speaks for the owner Peer (one Peer
 * for all of them, minted on first use, disposed with the plugin); every other request gets
 * undefined, so the cookie provider keeps handling the browser. The Host and Origin fences
 * run before any provider (connection/src/rpc-host.ts:87-95), so a non-loopback Host or a
 * cross-site marker never reaches this function.
 */
export function createHeaderProvider(options: HeaderProviderOptions): HeaderProvider {
  const name = options.headerName ?? GATE_HEADER
  let peer: PeerScope | undefined
  return {
    peer: () => peer,
    authenticate(request) {
      const value = headerValue(request.headers, name)
      if (value === undefined || !secretEquals(value, options.secret)) return undefined
      // A disposed Peer (the plugin is unloading) is not handed out again: the registry skips an aborted Peer anyway.
      if (peer === undefined || peer.signal.aborted) peer = options.createPeer()
      return peer
    },
  }
}
