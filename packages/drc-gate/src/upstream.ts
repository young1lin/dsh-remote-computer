// Requests and WebSocket upgrades towards the loopback DSH listener (the contract, "Streams":
// the headers the gate must set or rewrite). Port of crates/gate/src/upstream.rs on node:http,
// which gives full control of the Host header and of the handshake headers the WebSocket dial
// needs; nothing is retried here except the one re-auth and replay after a stale answer.
import { Agent, request as httpRequest, type IncomingMessage } from 'node:http'
import { randomBytes } from 'node:crypto'
import { headerValues, toRecord, upstreamRequestHeaders } from './headers.js'
import { Redactor, silentLogger, type Logger } from './log.js'
import { authority, origin, type Listener } from './token.js'
import { LoopbackAuthError, isStaleAnswer, type LoopbackAuth } from './loopback-auth.js'
import { AsyncQueue } from './async-queue.js'
import { FrameReader, acceptKey, closePayload, encodeFrame, parseClose } from './ws/rfc6455.js'
import type { Headers } from './codec/payload.js'

/** A request body: buffered (replayable: sent again after the one re-auth) or a stream from
 * the tunnel (sent once). */
export type RequestBody =
  | { kind: 'buffered'; bytes: Uint8Array }
  | { kind: 'stream'; source: AsyncIterable<Uint8Array>; abort: AbortController }

export interface UpstreamResponse {
  status: number
  /** The raw header pairs in wire order and case. */
  headers: Headers
  body: AsyncIterable<Uint8Array>
  /** Drop the request and the response (the stream is gone). */
  destroy(): void
}

export class UpstreamError extends Error {
  readonly kind: 'connect' | 'auth'

  constructor(kind: 'connect' | 'auth', message: string) {
    super(message)
    this.kind = kind
  }
}

/** A fresh Sec-WebSocket-Key: 16 random bytes, base64 (RFC 6455 section 4.1). */
export function newWebsocketKey(): string {
  return randomBytes(16).toString('base64')
}

/** What the DSH WebSocket delivered: a message, or how it ended. */
export type DshEvent =
  | { kind: 'message'; text: boolean; payload: Uint8Array }
  | { kind: 'closed'; code: number; reason: string }
  | { kind: 'failed'; message: string }
  | { kind: 'local' }

/** The WebSocket to DSH of one upgraded stream. */
export interface DshWebSocket {
  /** The 101 DSH answered: sec-websocket-accept (for the key this side sent) and the protocol DSH picked. */
  response: { status: number; headers: Headers }
  send(data: Uint8Array, text: boolean): void
  /** Close the socket (a close frame when it is still there). */
  close(): void
  /** The messages, then how it ended. */
  events(): AsyncIterable<DshEvent>
}

/** DSH refused the upgrade (no 101): its status and headers are the stream's answer. */
export class WsRefused extends Error {
  readonly status: number
  readonly headers: Headers

  constructor(status: number, headers: Headers) {
    super(`DSH refused the WebSocket upgrade with ${status}`)
    this.status = status
    this.headers = headers
  }
}

/** The loopback DSH listener with the loopback credential. */
export class Upstream {
  private readonly of: Listener
  private readonly auth: LoopbackAuth
  private readonly log: Logger
  private readonly redactor: Redactor
  private readonly agent = new Agent({ keepAlive: true, maxSockets: 64 })

  constructor(of: Listener, auth: LoopbackAuth, log: Logger = silentLogger, redactor: Redactor = new Redactor()) {
    this.of = of
    this.auth = auth
    this.log = log
    this.redactor = redactor
  }

  get listener(): Listener {
    return this.of
  }

  /** Send a proxied request to DSH; browser are the request headers as the browser side sent
   * them and the rewrite rules of headers.ts apply, then the credential. A stale answer
   * re-authenticates and replays a buffered body once; a streamed body's answer passes as it
   * came (the next request finds a fresh credential). */
  async request(method: string, pathAndQuery: string, browser: Headers, body: RequestBody): Promise<UpstreamResponse> {
    const headers = await this.decoratedHeaders(browser)
    const response = await this.send(method, pathAndQuery, headers, body)
    if (!isStaleAnswer(response.status, response.headers) || this.auth.retried) return response
    this.auth.retried = true
    if (body.kind !== 'buffered') {
      this.log.warn(`DSH answered ${response.status} to a streamed request; the credential is refreshed for the next one`)
      return response
    }
    this.log.info(`DSH answered ${response.status}; re-authenticating and retrying once`)
    response.destroy()
    const fresh = await this.decoratedHeaders(browser)
    return this.send(method, pathAndQuery, fresh, { kind: 'buffered', bytes: body.bytes })
  }

  /** Open a WebSocket to DSH: the browser's handshake headers with host and origin rewritten,
   * the browser's key when it travelled (so DSH's accept answers it), then the credential; a
   * stale refusal re-authenticates and dials once more. */
  async websocket(pathAndQuery: string, browser: Headers): Promise<DshWebSocket> {
    const key = headerValues(browser, 'sec-websocket-key')[0] ?? newWebsocketKey()
    const attempt = async (): Promise<DshWebSocket> => this.dial(pathAndQuery, browser, await this.decoratedHeaders(browser), key)
    try {
      return await attempt()
    } catch (error) {
      if (!(error instanceof WsRefused) || !isStaleAnswer(error.status, error.headers) || this.auth.retried) throw error
      this.auth.retried = true
      this.log.info(`DSH refused a WebSocket upgrade with ${error.status}; re-authenticating and retrying once`)
      return attempt()
    }
  }

  private async decoratedHeaders(browser: Headers): Promise<Record<string, string>> {
    const headers = toRecord(upstreamRequestHeaders(browser, this.of))
    for (const name of ['content-length', 'transfer-encoding', 'connection', 'expect']) delete headers[name]
    try {
      await this.auth.decorate(headers)
    } catch (error) {
      if (error instanceof LoopbackAuthError) throw new UpstreamError('auth', error.message)
      throw error
    }
    return headers
  }

  private send(method: string, pathAndQuery: string, headers: Record<string, string>, body: RequestBody): Promise<UpstreamResponse> {
    if (body.kind === 'buffered') headers['content-length'] = String(body.bytes.byteLength)
    const req = httpRequest({ host: this.of.host, port: this.of.port, method, path: pathAndQuery, headers, agent: this.agent })
    return new Promise<UpstreamResponse>((resolve, reject) => {
      req.on('response', (res) => {
        resolve({
          status: res.statusCode ?? 0,
          headers: rawPairs(res),
          body: res,
          destroy: () => {
            res.destroy()
            req.destroy()
          },
        })
      })
      req.on('error', (error) => reject(new UpstreamError('connect', this.redactor.text('DSH did not answer: ' + error.message))))
      if (body.kind === 'buffered') {
        req.end(Buffer.from(body.bytes))
        return
      }
      void this.pipeBody(req, body)
    })
  }

  /** A streamed request body: backpressure by write() and 'drain'; the Hub's close aborts it. */
  private async pipeBody(req: ReturnType<typeof httpRequest>, body: { source: AsyncIterable<Uint8Array>; abort: AbortController }): Promise<void> {
    const signal = body.abort.signal
    const onAbort = () => req.destroy(new Error('the stream was closed before the request body was complete'))
    signal.addEventListener('abort', onAbort, { once: true })
    try {
      for await (const chunk of body.source) {
        if (signal.aborted || req.destroyed) break
        if (!req.write(Buffer.from(chunk))) await new Promise<void>((resolve) => req.once('drain', resolve))
      }
      if (!signal.aborted && !req.destroyed) req.end()
    } catch (error) {
      req.destroy(error as Error)
    } finally {
      signal.removeEventListener('abort', onAbort)
    }
  }

  private dial(pathAndQuery: string, browser: Headers, headers: Record<string, string>, key: string): Promise<DshWebSocket> {
    const handshake: Record<string, string> = { ...headers, host: authority(this.of), connection: 'Upgrade', upgrade: 'websocket', 'sec-websocket-version': '13', 'sec-websocket-key': key, origin: origin(this.of) }
    const protocol = headerValues(browser, 'sec-websocket-protocol')[0]
    if (protocol !== undefined && !/[\r\n]/.test(protocol)) handshake['sec-websocket-protocol'] = protocol
    delete handshake['sec-websocket-extensions']
    const req = httpRequest({ host: this.of.host, port: this.of.port, path: pathAndQuery, headers: handshake, agent: false })
    return new Promise<DshWebSocket>((resolve, reject) => {
      req.on('upgrade', (res, socket, head) => {
        const accepted = res.headers['sec-websocket-accept']
        if (typeof accepted !== 'string' || accepted !== acceptKey(key)) {
          socket.destroy()
          reject(new UpstreamError('connect', 'DSH answered 101 with a wrong Sec-WebSocket-Accept'))
          return
        }
        resolve(new DshSocket(socket, head, { status: 101, headers: rawPairs(res) }))
      })
      req.on('response', (res) => {
        const status = res.statusCode ?? 0
        const headers = rawPairs(res)
        const refused = () => reject(new WsRefused(status, headers))
        res.resume()
        res.on('end', refused)
        res.on('aborted', refused)
        res.on('error', refused)
      })
      req.on('error', (error) => reject(new UpstreamError('connect', this.redactor.text('the WebSocket handshake with DSH failed: ' + error.message))))
      req.end()
    })
  }

  /** Drop the keep-alive sockets (the gate is stopping). */
  dispose(): void {
    this.agent.destroy()
  }
}

function rawPairs(res: IncomingMessage): Headers {
  const pairs: Headers = []
  for (let i = 0; i + 1 < res.rawHeaders.length; i += 2) pairs.push([res.rawHeaders[i] as string, res.rawHeaders[i + 1] as string])
  return pairs
}

/** The DSH WebSocket of one stream over the upgraded socket: protocol-level pings are answered
 * here (control frames never travel on the tunnel), a close is echoed, and every data message
 * is one event. */
class DshSocket implements DshWebSocket {
  readonly response: { status: number; headers: Headers }
  private readonly socket: import('node:net').Socket
  private readonly reader = new FrameReader()
  private readonly queue = new AsyncQueue<DshEvent>()
  private closing = false

  constructor(socket: import('node:net').Socket, head: Buffer, response: { status: number; headers: Headers }) {
    this.socket = socket
    this.response = response
    socket.on('data', (chunk: Buffer) => this.onBytes(chunk))
    socket.on('error', (error) => this.end({ kind: 'failed', message: 'the DSH WebSocket failed: ' + error.message }))
    socket.on('close', () => this.end({ kind: 'closed', code: 1006, reason: 'DSH closed the WebSocket' }))
    if (head.byteLength > 0) this.onBytes(head)
  }

  send(data: Uint8Array, text: boolean): void {
    if (!this.socket.destroyed) this.socket.write(encodeFrame(text ? 0x1 : 0x2, data, true))
  }

  close(): void {
    if (this.closing || this.socket.destroyed) return
    this.closing = true
    this.socket.write(encodeFrame(0x8, closePayload(1000, ''), true))
    this.socket.end()
    this.end({ kind: 'local' })
  }

  events(): AsyncIterable<DshEvent> {
    const queue = this.queue
    return {
      [Symbol.asyncIterator]() {
        return {
          next: async () => {
            const event = await queue.next()
            return event === undefined ? { value: undefined, done: true } : { value: event, done: false }
          },
        }
      },
    }
  }

  private onBytes(chunk: Buffer): void {
    let messages
    try {
      messages = this.reader.push(new Uint8Array(chunk))
    } catch (error) {
      this.socket.destroy()
      this.end({ kind: 'failed', message: 'the DSH WebSocket failed: ' + (error as Error).message })
      return
    }
    for (const message of messages) {
      if (message.opcode === 0x9) {
        if (!this.socket.destroyed) this.socket.write(encodeFrame(0xa, message.payload, true))
      } else if (message.opcode === 0xa) {
        // The pong of a ping we never send: nothing to do.
      } else if (message.opcode === 0x8) {
        const close = parseClose(message.payload)
        if (!this.closing) {
          this.closing = true
          if (!this.socket.destroyed) this.socket.write(encodeFrame(0x8, closePayload(close.code, ''), true))
          this.socket.end()
        }
        this.end({ kind: 'closed', code: close.code, reason: close.reason })
      } else {
        this.queue.push({ kind: 'message', text: message.opcode === 0x1, payload: message.payload })
      }
    }
  }

  private end(event: DshEvent): void {
    if (!this.queue.isClosed) {
      this.queue.push(event)
      this.queue.close()
    }
  }
}
