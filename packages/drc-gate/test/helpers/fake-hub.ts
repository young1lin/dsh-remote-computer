// The server side of page-tunnel/0 for tests: an in-process Hub endpoint at /tunnel that
// completes the WebSocket handshake itself (so it sees the gate's raw bytes), verifies the
// hello's signature the way the Rust Hub does (verifyHelloAuth of the shared client), answers
// welcome and tunnel-ready, and records every frame and text it gets afterwards.
import { createServer, type IncomingMessage } from 'node:http'
import type { Duplex } from 'node:stream'
import type { AddressInfo } from 'node:net'
import { verifyHelloAuth, type HelloAuthFields } from '@dsh-remote-computer/client-ts/shared/hello-auth'
import { decode, encode, type Frame } from '../../src/codec/frame.js'
import { acceptKey, closePayload, encodeFrame, FrameReader, parseClose } from '../../src/ws/rfc6455.js'
import { tunnelReady, type TunnelReady } from '../../src/codec/connection.js'

export interface FakeHubOptions {
  /** The limits tunnel-ready advertises (the contract's defaults for the rest). */
  ready?: Partial<TunnelReady>
  /** After the hello: close 1008 with "bad_join_ticket: <reason>" instead of welcoming. */
  refuseJoin?: string
  /** After the hello: close 1008 "REFUSED_HELLO: <reason>". */
  refuseHello?: string
  /** After the hello, on the first so many connections: close 1013 "store_unavailable" with no frame before it. */
  storeUnavailableFirst?: number
  /** Close the tunnel with 1001 this many ms after tunnel-ready. */
  closeAfterReadyMs?: number
  /** Answer binary pings with pongs (default true). */
  answerPings?: boolean
  /** Answer text {"t":"ping"} with {"t":"pong"} (default true). */
  answerTextPings?: boolean
  /** Send {"t":"machine-confirmed","grantExpiresAtMs":...} this many ms after tunnel-ready. */
  confirmAfterReadyMs?: number
  /** The grantExpiresAtMs of that frame (default: 2030-01-01T00:00:00Z, in ms). */
  confirmGrantExpiresAtMs?: number | null
  /** Answer text {"t":"machine-leave"} with close 1008 machine_left (default true). */
  answerLeave?: boolean
  /** Answer text {"t":"revoke-access","account":A} with {"t":"access-revoked","account":A,"name":"Account A"} (default true). */
  answerRevoke?: boolean
}

/** 2030-01-01T00:00:00Z in epoch ms: the fake's default grant expiry. */
export const DEFAULT_GRANT_EXPIRES_AT_MS = 1893456000000

export interface HelloRecord {
  hello: Record<string, unknown>
  verdict: string
}

interface Conn {
  ready: boolean
  socket: Duplex
  reader: FrameReader
}

export class FakeHub {
  private readonly options: FakeHubOptions
  private readonly server = createServer((_req, res) => {
    res.statusCode = 404
    res.end()
  })
  private conn: Conn | undefined
  readonly hellos: HelloRecord[] = []
  readonly machines: Record<string, unknown>[] = []
  /** Every frame after tunnel-ready, pongs included. */
  readonly frames: Frame[] = []
  /** Every text frame after tunnel-ready. */
  readonly texts: string[] = []
  /** The machine-leave frames the gate sent. */
  readonly leaves: string[] = []
  /** The closes this fake sent. */
  readonly closes: { code: number; reason: string; at: number }[] = []
  /** The close frames the gate sent (code and reason as it gave them). */
  readonly clientCloses: { code: number; reason: string; at: number }[] = []
  url = ''
  origin = ''
  connections = 0

  constructor(options: FakeHubOptions = {}) {
    this.options = options
  }

  async start(): Promise<void> {
    this.server.on('upgrade', (req, socket) => this.onUpgrade(req, socket))
    await new Promise<void>((resolve) => this.server.listen(0, '127.0.0.1', resolve))
    const address = this.server.address() as AddressInfo
    this.origin = 'http://127.0.0.1:' + address.port
    this.url = 'ws://127.0.0.1:' + address.port + '/tunnel'
  }

  async stop(): Promise<void> {
    this.conn?.socket.destroy()
    await new Promise<void>((resolve) => this.server.close(() => resolve()))
  }

  /** Send a page-tunnel frame on the current connection. */
  send(frame: Frame): void {
    if (!this.conn) throw new Error('no connection')
    this.conn.socket.write(encodeFrame(0x2, encode(frame), false))
  }

  /** Send raw bytes as one binary message (a frame the codec should refuse). */
  sendRaw(bytes: Uint8Array): void {
    if (!this.conn) throw new Error('no connection')
    this.conn.socket.write(encodeFrame(0x2, bytes, false))
  }

  sendText(text: string): void {
    if (!this.conn) throw new Error('no connection')
    this.conn.socket.write(encodeFrame(0x1, new TextEncoder().encode(text), false))
  }

  close(code: number, reason: string): void {
    if (!this.conn) return
    const socket = this.conn.socket
    this.closes.push({ code, reason, at: Date.now() })
    socket.write(encodeFrame(0x8, closePayload(code, reason), false))
    socket.end()
  }

  /** The frames of one type and stream. */
  of(type: Frame['type'], stream?: number): Frame[] {
    return this.frames.filter((frame) => frame.type === type && (stream === undefined || ('stream' in frame && frame.stream === stream)))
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

  private onUpgrade(req: IncomingMessage, socket: Duplex): void {
    if (req.url !== '/tunnel') {
      socket.destroy()
      return
    }
    this.connections += 1
    const conn: Conn = { ready: false, socket, reader: new FrameReader() }
    this.conn = conn
    const key = req.headers['sec-websocket-key']
    const protocol = req.headers['sec-websocket-protocol']
    socket.write('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ' + acceptKey(String(key)) + '\r\n' + (protocol === undefined ? '' : 'Sec-WebSocket-Protocol: ' + String(protocol) + '\r\n') + '\r\n')
    socket.on('error', () => {})
    socket.on('close', () => {
      if (this.conn === conn) this.conn = undefined
    })
    socket.on('data', (chunk: Buffer) => {
      let messages
      try {
        messages = conn.reader.push(new Uint8Array(chunk))
      } catch {
        socket.destroy()
        return
      }
      for (const message of messages) {
        if (message.opcode === 0x8) {
          const close = parseClose(message.payload)
          this.clientCloses.push({ ...close, at: Date.now() })
          socket.end()
          continue
        }
        if (message.opcode === 0x9) {
          socket.write(encodeFrame(0xa, message.payload, false))
          continue
        }
        if (message.opcode === 0x1) {
          this.onText(new TextDecoder().decode(message.payload), conn)
          continue
        }
        if (message.opcode === 0x2) {
          if (!conn.ready) continue
          const decoded = decode(message.payload)
          if (!decoded.ok) continue
          this.frames.push(decoded.value)
          if (decoded.value.type === 'ping' && this.options.answerPings !== false) this.send({ type: 'pong' })
        }
      }
    })
  }

  private onText(text: string, conn: Conn): void {
    let value: Record<string, unknown>
    try {
      value = JSON.parse(text) as Record<string, unknown>
    } catch {
      return
    }
    if (value['t'] === 'hello') {
      const fields: HelloAuthFields = { deviceId: String(value['deviceId']), role: 'host', room: String(value['room']) }
      const verdict = verifyHelloAuth(value['auth'], fields)
      this.hellos.push({ hello: value, verdict: verdict.ok ? 'ok' : verdict.reason })
      if (this.connections <= (this.options.storeUnavailableFirst ?? 0)) {
        this.close(1013, 'store_unavailable')
        return
      }
      if (this.options.refuseJoin !== undefined) {
        this.close(1008, 'bad_join_ticket: ' + this.options.refuseJoin)
        return
      }
      const refused = this.options.refuseHello ?? (verdict.ok ? undefined : 'signature: ' + verdict.reason)
      if (refused !== undefined) {
        this.close(1008, 'REFUSED_HELLO: ' + refused)
        return
      }
      this.sendText(JSON.stringify({ t: 'welcome', connId: 'conn-' + this.connections }))
      return
    }
    if (value['t'] === 'machine') {
      this.machines.push(value)
      const ready = { ...tunnelReady(), ...this.options.ready }
      this.sendText(JSON.stringify(ready))
      conn.ready = true
      if (this.options.closeAfterReadyMs !== undefined) {
        setTimeout(() => this.close(1001, 'test: the Hub went away'), this.options.closeAfterReadyMs)
      }
      if (this.options.confirmAfterReadyMs !== undefined) {
        setTimeout(() => this.confirm(), this.options.confirmAfterReadyMs)
      }
      return
    }
    if (!conn.ready) return
    this.texts.push(text)
    if (value['t'] === 'ping' && this.options.answerTextPings !== false) {
      this.sendText('{"t":"pong"}')
      return
    }
    if (value['t'] === 'machine-leave') {
      this.leaves.push(text)
      if (this.options.answerLeave !== false) this.close(1008, 'machine_left')
      return
    }
    if (value['t'] === 'revoke-access' && this.options.answerRevoke !== false) {
      const account = String(value['account'])
      this.sendText(JSON.stringify({ t: 'access-revoked', account, name: 'Account ' + account }))
    }
  }

  /** The Hub's confirmation of a join, as the contract's text frame. */
  confirm(): void {
    this.sendText(JSON.stringify({ t: 'machine-confirmed', grantExpiresAtMs: this.options.confirmGrantExpiresAtMs === undefined ? DEFAULT_GRANT_EXPIRES_AT_MS : this.options.confirmGrantExpiresAtMs }))
  }
}
