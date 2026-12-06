// How the gate authenticates its loopback requests to the official DSH listener. Two variants.
// header(): the private header that a DSH with an authentication registry (0.2.3-alpha and
// later) answers with the owner Peer. token(): a token source mints the official cookie with
// GET /?token= and stamps it; the Rust gate reads the token from the file or env of a harness,
// the plugin from the connection service in process (the installed 0.2.2-rc.5 has no
// registry). decorate() is called
// before every upstream request; the gate sets `retried` after a stale answer (401, 403 or a 303
// to a login page) and the next decorate() re-authenticates, once per stream. Every secret is
// registered with the shared redactor, so no log line ever carries it.
import { sharedRedactor } from './log.js'

export interface LoopbackAuth {
  /** Put the credential on the request headers (overwriting any inbound copy of the name). */
  decorate(headers: Record<string, string>): Promise<void>
  /** Set by the gate after a stale answer: the next decorate() re-authenticates (one retry per stream). */
  retried: boolean
}

/** A launch token, read again on every call so a rotated file is picked up. */
export interface TokenSource {
  token(): Promise<string>
}

export class LoopbackAuthError extends Error {
  readonly kind: 'token' | 'connect' | 'no_cookie'
  readonly status: number | undefined

  constructor(kind: 'token' | 'connect' | 'no_cookie', message: string, status?: number) {
    super(message)
    this.kind = kind
    this.status = status
  }
}

/** A stale answer from DSH: 401 or 403 (the Rust gate's rule), or a 303 that sends the request
 * to a login page. */
export function isStaleAnswer(status: number, headers: readonly (readonly [string, string])[] | Record<string, string | string[] | undefined>): boolean {
  if (status === 401 || status === 403) return true
  if (status !== 303) return false
  let location: string | undefined
  if (Array.isArray(headers)) location = headers.find(([name]) => name.toLowerCase() === 'location')?.[1]
  else {
    const value = Object.entries(headers).find(([name]) => name.toLowerCase() === 'location')?.[1]
    location = Array.isArray(value) ? value[0] : value
  }
  return location !== undefined && /login/i.test(location)
}

class TokenAuth implements LoopbackAuth {
  retried = false
  private readonly source: TokenSource
  private readonly upstream: string
  private readonly fetchImpl: typeof fetch
  private cookie: string | undefined
  private mints = 0
  private inflight: Promise<void> | undefined

  constructor(source: TokenSource, upstream: string, fetchImpl?: typeof fetch) {
    this.source = source
    this.upstream = upstream.replace(/\/+$/, '')
    this.fetchImpl = fetchImpl ?? ((input, init) => globalThis.fetch(input, init))
  }

  /** How many mints were performed. */
  get mintCount(): number {
    return this.mints
  }

  async decorate(headers: Record<string, string>): Promise<void> {
    if (this.retried || this.cookie === undefined) {
      this.retried = false
      await this.mint()
    }
    headers['cookie'] = this.cookie ?? ''
  }

  private async mint(): Promise<void> {
    if (!this.inflight) {
      this.inflight = this.mintOnce().finally(() => {
        this.inflight = undefined
      })
    }
    await this.inflight
  }

  /** The cookie DSH issues for this process's token: GET /?token=<t>, the redirect not followed,
   * the pair before the first ;` kept and its attributes dropped. */
  private async mintOnce(): Promise<void> {
    let token: string
    try {
      token = await this.source.token()
    } catch (error) {
      throw new LoopbackAuthError('token', 'the launch token is unavailable: ' + (error as Error).message)
    }
    sharedRedactor.hide(token)
    let response: Response
    try {
      response = await this.fetchImpl(this.upstream + '/?token=' + encodeURIComponent(token), { method: 'GET', redirect: 'manual' })
    } catch (error) {
      throw new LoopbackAuthError('connect', 'DSH did not answer the cookie mint: ' + sharedRedactor.text((error as Error).message))
    }
    const setCookies = typeof response.headers.getSetCookie === 'function' ? response.headers.getSetCookie() : [response.headers.get('set-cookie') ?? '']
    const first = setCookies[0] ?? ''
    const pair = first.split(';')[0]?.trim() ?? ''
    if (!pair.includes('=')) {
      await response.body?.cancel()
      throw new LoopbackAuthError('no_cookie', `DSH answered the cookie mint with ${response.status} and no Set-Cookie`, response.status)
    }
    await response.body?.cancel()
    sharedRedactor.hide(pair)
    sharedRedactor.hide(pair.slice(pair.indexOf('=') + 1))
    this.mints += 1
    this.cookie = pair
  }
}

class HeaderAuth implements LoopbackAuth {
  retried = false
  private readonly name: string
  private readonly value: string

  constructor(name: string, value: string) {
    this.name = name.toLowerCase()
    this.value = value
    sharedRedactor.hide(value)
  }

  async decorate(headers: Record<string, string>): Promise<void> {
    this.retried = false
    headers[this.name] = this.value
  }
}

export const loopbackAuth = {
  /** The official cookie, minted from the token source against the loopback upstream. */
  token(source: TokenSource, upstream: string, fetchImpl?: typeof fetch): LoopbackAuth {
    return new TokenAuth(source, upstream, fetchImpl)
  },
  /** A private header the plugin's authentication provider issues; always set fresh on a
   * request, never forwarded from the browser's headers. */
  header(name: string, value: string): LoopbackAuth {
    return new HeaderAuth(name, value)
  },
}
