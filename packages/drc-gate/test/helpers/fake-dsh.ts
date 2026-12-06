// The official DSH listener of a test: an in-process loopback HTTP server that mints the
// official cookie for a token (GET /?token=), answers a stale cookie with 401 (or 403, or a
// 303 to /login), refuses a foreign Origin, echoes requests and bodies, serves big and slow
// bodies, and upgrades /api/remote.mux to an echoing WebSocket (the handshake done by hand, so
// the dial's headers are visible). It records what it got.
import { createServer, type IncomingMessage, type ServerResponse } from 'node:http'
import type { Duplex } from 'node:stream'
import type { AddressInfo } from 'node:net'
import { acceptKey, closePayload, encodeFrame, FrameReader } from '../../src/ws/rfc6455.js'

export interface Recorded {
  method: string
  url: string
  headers: Record<string, string | string[] | undefined>
  body: Buffer
}

export class FakeDsh {
  readonly server = createServer((req, res) => {
    void this.onRequest(req, res)
  })
  origin = ''
  /** A fake launch token; a test asserts it never reaches a log line. */
  token = 'tok_live_0123456789abcdef0123456789'
  cookie = 'dsh-auth=cookie-generation-1'
  private generation = 1
  minted = 0
  readonly requests: Recorded[] = []
  readonly upgrades: Recorded[] = []
  /** How a request without a valid credential is answered. */
  staleMode: '401' | '403' | 'login' = '401'
  /** The private header the plugin's authentication provider issues (header mode). */
  requiredHeader: { name: string; value: string } | undefined
  /** Refuse the WebSocket upgrade at /api/remote.mux with this status. */
  refuseUpgrade = false
  readonly wsReceived: { text: boolean; payload: Uint8Array }[] = []
  /** Paths whose response was cut off before it finished (the gate dropped the request). */
  readonly aborted: string[] = []
  private readonly wsSockets = new Set<Duplex>()

  get wsOpen(): number {
    return this.wsSockets.size
  }

  constructor() {
    this.server.on('upgrade', (req, socket, head) => this.onUpgrade(req, socket, head))
  }

  async start(): Promise<void> {
    await new Promise<void>((resolve) => this.server.listen(0, '127.0.0.1', resolve))
    this.origin = 'http://127.0.0.1:' + (this.server.address() as AddressInfo).port
  }

  async stop(): Promise<void> {
    for (const socket of this.wsSockets) socket.destroy()
    this.server.closeAllConnections()
    await new Promise<void>((resolve) => this.server.close(() => resolve()))
  }

  /** Wait until the probe returns a value (polls every 10 ms). */
  async waitFor<T>(probe: () => T | undefined | false, timeoutMs = 4000, what = 'condition'): Promise<T> {
    const until = Date.now() + timeoutMs
    for (;;) {
      const value = probe()
      if (value !== undefined && value !== false) return value
      if (Date.now() > until) throw new Error('timed out waiting for ' + what)
      await new Promise((resolve) => setTimeout(resolve, 10))
    }
  }

  /** DSH restarted with new keys: the old cookie is stale from now on. */
  rotateCookie(): void {
    this.generation += 1
    this.cookie = 'dsh-auth=cookie-generation-' + this.generation
  }

  authenticated(req: IncomingMessage): boolean {
    if (this.requiredHeader !== undefined) return req.headers[this.requiredHeader.name] === this.requiredHeader.value
    const cookies = String(req.headers['cookie'] ?? '')
      .split(';')
      .map((part) => part.trim())
    return cookies.includes(this.cookie)
  }

  private answerStale(res: ServerResponse): void {
    if (this.staleMode === '403') res.statusCode = 403
    else if (this.staleMode === 'login') {
      res.statusCode = 303
      res.setHeader('location', this.origin + '/login?next=%2F')
    } else res.statusCode = 401
    res.end('stale credential')
  }

  private async onRequest(req: IncomingMessage, res: ServerResponse): Promise<void> {
    const url = new URL(req.url ?? '/', 'http://placeholder')
    res.on('close', () => {
      if (!res.writableFinished) this.aborted.push(url.pathname)
    })
    const body = await readAll(req)
    this.requests.push({ method: String(req.method), url: String(req.url), headers: req.headers, body })
    if (url.pathname === '/' && url.searchParams.has('token')) {
      if (url.searchParams.get('token') !== this.token) {
        res.statusCode = 403
        res.end('unknown token')
        return
      }
      this.minted += 1
      res.statusCode = 303
      res.setHeader('location', '/')
      res.setHeader('set-cookie', this.cookie + '; Path=/; HttpOnly; SameSite=Strict')
      res.end()
      return
    }
    if (!this.authenticated(req)) {
      this.answerStale(res)
      return
    }
    if (req.headers['origin'] !== undefined && req.headers['origin'] !== this.origin) {
      res.statusCode = 403
      res.end('origin refused')
      return
    }
    switch (url.pathname) {
      case '/api/hello': {
        res.statusCode = 200
        res.setHeader('content-type', 'application/json')
        res.setHeader('set-cookie', 'evil=1; Path=/')
        res.setHeader('x-saw-host', String(req.headers['host']))
        res.setHeader('x-saw-origin', String(req.headers['origin']))
        res.setHeader('x-saw-referer', String(req.headers['referer']))
        res.setHeader('x-saw-cookie', String(req.headers['cookie']))
        res.setHeader('x-saw-auth', String(req.headers['x-dsh-auth']))
        res.end(JSON.stringify({ ok: true, method: req.method }))
        return
      }
      case '/api/echo': {
        res.statusCode = 200
        res.setHeader('content-type', 'application/octet-stream')
        res.setHeader('x-saw-method', String(req.method))
        res.setHeader('x-saw-content-length', String(req.headers['content-length']))
        res.setHeader('x-saw-transfer-encoding', String(req.headers['transfer-encoding']))
        res.end(body)
        return
      }
      case '/api/big': {
        const size = Number(url.searchParams.get('size') ?? '65536')
        res.statusCode = 200
        res.setHeader('content-type', 'application/octet-stream')
        res.write(Buffer.alloc(size, 1))
        res.end(Buffer.alloc(size, 2))
        return
      }
      case '/api/slow': {
        res.statusCode = 200
        res.write('a')
        setTimeout(() => {
          res.write('b')
          setTimeout(() => res.end('c'), 30)
        }, 30)
        return
      }
      case '/api/never': {
        // A body that stays open until the gate drops the request.
        res.statusCode = 200
        res.write('a')
        return
      }
      case '/api/broken': {
        // The connection dies after the head and a first chunk (an upstream error mid-body).
        res.statusCode = 200
        res.setHeader('content-type', 'application/octet-stream')
        res.write('partial')
        setTimeout(() => res.socket?.destroy(), 20)
        return
      }
      default:
        res.statusCode = 404
        res.end('not found')
    }
  }

  private onUpgrade(req: IncomingMessage, socket: Duplex, head: Buffer): void {
    const url = new URL(req.url ?? '/', 'http://placeholder')
    this.upgrades.push({ method: 'GET', url: String(req.url), headers: req.headers, body: head })
    if (url.pathname !== '/api/remote.mux') {
      socket.write('HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n')
      socket.end()
      return
    }
    if (this.refuseUpgrade) {
      socket.write('HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nContent-Length: 14\r\nConnection: close\r\n\r\nno websocket\r\n')
      socket.end()
      return
    }
    if (!this.authenticated(req)) {
      socket.write('HTTP/1.1 401 Unauthorized\r\nContent-Type: text/plain\r\nContent-Length: 7\r\nConnection: close\r\n\r\nstale\r\n')
      socket.end()
      return
    }
    if (req.headers['origin'] !== this.origin) {
      socket.write('HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n')
      socket.end()
      return
    }
    const key = String(req.headers['sec-websocket-key'])
    const protocol = req.headers['sec-websocket-protocol']
    const echo = protocol === undefined ? '' : Array.isArray(protocol) ? 'Sec-WebSocket-Protocol: ' + String(protocol[0]) + '\r\n' : 'Sec-WebSocket-Protocol: ' + protocol + '\r\n'
    socket.write('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ' + acceptKey(key) + '\r\n' + echo + 'Sec-WebSocket-Extensions: permessage-deflate\r\n\r\n')
    const reader = new FrameReader()
    this.wsSockets.add(socket)
    socket.on('error', () => {})
    socket.on('close', () => this.wsSockets.delete(socket))
    const onBytes = (chunk: Buffer) => {
      let messages
      try {
        messages = reader.push(new Uint8Array(chunk))
      } catch {
        socket.destroy()
        return
      }
      for (const message of messages) {
        if (message.opcode === 0x9) socket.write(encodeFrame(0xa, message.payload, false))
        else if (message.opcode === 0x8) {
          socket.write(encodeFrame(0x8, message.payload, false))
          socket.end()
        } else if (message.opcode === 0x1 || message.opcode === 0x2) {
          this.wsReceived.push({ text: message.opcode === 0x1, payload: message.payload })
          socket.write(encodeFrame(message.opcode, message.payload, false))
        }
      }
    }
    socket.on('data', onBytes)
    if (head.byteLength > 0) onBytes(head)
  }

  /** Send a data message from DSH to the gate on the WebSocket. */
  wsSend(text: boolean, payload: Uint8Array): void {
    for (const socket of this.wsSockets) socket.write(encodeFrame(text ? 0x1 : 0x2, payload, false))
  }

  wsClose(code: number, reason: string): void {
    for (const socket of this.wsSockets) {
      socket.write(encodeFrame(0x8, closePayload(code, reason), false))
      socket.end()
    }
  }

  /** A protocol-level ping from DSH (the gate must answer on the socket, never on the tunnel). */
  wsPing(payload: Uint8Array): void {
    for (const socket of this.wsSockets) socket.write(encodeFrame(0x9, payload, false))
  }
}

async function readAll(stream: IncomingMessage): Promise<Buffer> {
  const chunks: Buffer[] = []
  for await (const chunk of stream) chunks.push(chunk as Buffer)
  return Buffer.concat(chunks)
}
