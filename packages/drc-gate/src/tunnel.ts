// The tunnel client: one WebSocket to the Hub's /tunnel, the signed hello that opens the
// page-tunnel/0 connection (role host, the tunnel capability, the optional join ticket), welcome,
// the machine announcement, tunnel-ready, the heartbeat, and the stream table. Port of
// crates/gate/src/tunnel.rs. A refused join ticket, a refused hello or a changed Hub key ends the
// client for good; everything else reconnects with backoff (1 s, doubling, capped at 30 s) and
// every stream dies with its tunnel. A 1013 store_unavailable close (the Hub's account store did
// not answer) is explicitly not a refusal: the gate tries again, a join with the same ticket. The
// Hub closing a served tunnel with 1008 machine_revoked (or machine_left the gate did not ask for)
// ends the client for good as 'revoked' (R5 of the 2026-12-04 flow review); the Hub's
// access-revoked is reported, and revokeAccess() sends revoke-access, queued while the tunnel is
// down and sent first at the next tunnel-ready, as the Rust gate's control channel does.
import type { HelloAuth, HelloAuthFields, HelloSigner } from '@dsh-remote-computer/client-ts/shared/hello-auth'
import { CAPABILITY, limitsOf, machineMessage, maxMessageBytesOf, parseConnectionMessage, type TunnelReady } from './codec/connection.js'
import { decodeErrorText, decodeWithLimits, encode, peek, type DecodeError, type Frame } from './codec/frame.js'
import { closeReason, type OpenRequest } from './codec/payload.js'
import { AsyncQueue } from './async-queue.js'
import { isWebsocketUpgrade } from './headers.js'
import { Redactor, silentLogger, type Logger } from './log.js'
import type { Upstream } from './upstream.js'
import { serveHttpStream, type LiveStream } from './stream/http.js'
import { serveWebSocketStream } from './stream/websocket.js'
import type { StreamCtx } from './stream/context.js'

/** The Hub's close reason that refuses a join ticket (the contract, "Joining with a ticket"). */
export const BAD_JOIN_TICKET = 'bad_join_ticket'
/** The Hub's close reason when its account store did not answer a hello or a join (R4 of the
 * 2026-12-04 flow review), with the close code TRY_AGAIN_LATER: not terminal. */
export const STORE_UNAVAILABLE = 'store_unavailable'
/** RFC 6455 close code 1013, "Try Again Later". */
export const TRY_AGAIN_LATER = 1013
/** The start of the Hub's close reason when it threw the machine out (1008; the contract,
 * "Access and mutual revocation"). Terminal. */
export const MACHINE_REVOKED = 'machine_revoked'
/** The start of the Hub's close reason answering machine-leave (1008). Terminal. */
export const MACHINE_LEFT = 'machine_left'
/** What revoke-access names: the account's id on the Hub, as a decimal string. */
const ACCOUNT_ID = /^[0-9]{1,19}$/

/** The slice of a WebSocket the client needs: the global constructor (Node 22+, browsers) or a test double. */
export interface TunnelSocket {
  readyState: number
  binaryType: string
  send(data: string | Uint8Array): void
  close(code?: number, reason?: string): void
  addEventListener(type: string, listener: (event: { data?: unknown; code?: number; reason?: string; message?: string }) => void): void
}

export type SocketFactory = (url: string) => TunnelSocket

export const globalSocketFactory: SocketFactory = (url) => {
  const ctor = (globalThis as unknown as { WebSocket?: new (url: string) => TunnelSocket }).WebSocket
  if (!ctor) throw new Error('this Node has no global WebSocket (22 or newer is needed)')
  return new ctor(url)
}

/** The `room` member of every hello: page-tunnel/0 requires it and signs it, the Hub verifies it
 * inside the signature and reads it nowhere else, so the gate sends this one value (the Rust gate
 * sends the same). */
export const HELLO_ROOM = 'Home'

export interface TunnelDevice {
  deviceId: string
  name: string
  dshVersion?: string
}

export interface TunnelClientOptions {
  /** ws://host[:port]/tunnel. */
  hubUrl: string
  device: TunnelDevice
  /** The credential builder: createHelloSigner(signSk) of the shared client, or the plugin's own. */
  helloSigner: HelloSigner
  pluginVersion: string
  /** The free JSON of the machine announcement. */
  capabilities: unknown
  /** The join ticket; the hello then carries join: { ticket }. */
  join?: string
  upstream: Upstream
  log?: Logger
  redactor?: Redactor
  handshakeTimeoutMs?: number
  socketFactory?: SocketFactory
  /** The welcome arrived (after a handshake the gate cannot check: the Hub's welcome is unsigned
   * today); a verdict other than ok ends the tunnel for good. */
  onWelcome?: (welcome: Record<string, unknown>) => 'ok' | 'hub-changed' | 'refused'
  /** tunnel-ready was reached. */
  onReady?: (ready: TunnelReady) => void
  /** A connection attempt starts. */
  onConnecting?: () => void
  /** A session ended and a reconnect follows. */
  onOffline?: (end: SessionEnd) => void
  /** The Hub sent machine-confirmed (the text frame) after tunnel-ready. */
  onConfirmed?: (info: ConfirmedInfo) => void
  /** The Hub sent access-revoked: an account's access to this machine is gone. */
  onAccessRevoked?: (info: AccessRevokedInfo) => void
  /** How long leave() waits for the Hub's close before it ends the tunnel itself. */
  leaveTimeoutMs?: number
}

/** The Hub's confirmation of a join: when the grant expires (epoch ms); null, never. */
export type ConfirmedInfo = { grantExpiresAtMs: number | null }

/** The Hub's access-revoked: the account's id (a decimal string) and its display name. */
export type AccessRevokedInfo = { account: string; name: string }

/** What revokeAccess() did: on the wire now, or kept for the next tunnel-ready. */
export type RevokeOutcome = 'sent' | 'queued'

/** leave() waits this long for the Hub's close (1008 machine_left) before it stops itself. */
export const LEAVE_WAIT_MS = 5_000

/** How a session ended; the last five kinds end the client for good. */
export type SessionEnd =
  | { kind: 'served'; reason: string }
  | { kind: 'failed'; reason: string }
  | { kind: 'bad-ticket'; reason: string }
  | { kind: 'refused'; reason: string }
  | { kind: 'hub-changed'; reason: string }
  | { kind: 'revoked'; reason: string }
  | { kind: 'stopped' }

/** Reconnect delays after a lost session: 1 s, doubling, capped at 30 s (the contract). */
export const BACKOFF_START_MS = 1000
export const BACKOFF_MAX_MS = 30_000

type WelcomeOutcome =
  | { ok: true; value: Record<string, unknown> }
  | { ok: false; why: 'closed'; code: number; reason: string }
  | { ok: false; why: 'timeout' }
  | { ok: false; why: 'error'; message: string }
  | { ok: false; why: 'json'; message: string }

export class TunnelClient {
  private readonly options: TunnelClientOptions
  private readonly log: Logger
  private readonly redactor: Redactor
  private stopped = false
  private socket: TunnelSocket | undefined
  private readonly streams = new Map<number, LiveStream>()
  private wake: (() => void) | undefined
  private leaving = false
  /** The session that reached tunnel-ready, and a promise that resolves when it ends. */
  private serving: { socket: TunnelSocket; ended: Promise<void> } | undefined
  private connections = 0
  /** revoke-access frames asked while no tunnel was ready, sent first at the next tunnel-ready. */
  private readonly outbox: string[] = []
  /** Resolves when the client ended for good. */
  readonly done: Promise<SessionEnd>

  constructor(options: TunnelClientOptions) {
    this.options = options
    this.log = options.log ?? silentLogger
    this.redactor = options.redactor ?? new Redactor()
    this.done = this.run()
  }

  /** How many connections were attempted so far. */
  get connectionCount(): number {
    return this.connections
  }

  /** The live streams of the current session. */
  get liveStreams(): number {
    return this.streams.size
  }

  /** End the tunnel and every stream; done() resolves with stopped. */
  stop(): void {
    if (this.stopped) return
    this.stopped = true
    this.wake?.()
    try {
      this.socket?.close(1000, 'the gate stopped')
    } catch {
      // Already closed.
    }
  }

  /** Revoke an account's access to this machine (the contract's revoke-access; the account's id
   * on the Hub as a decimal string). Sent now on a ready tunnel, else kept and sent first at the
   * next tunnel-ready. The Hub answers access-revoked once the access is gone. Throws TypeError
   * on an id that is not a decimal number. */
  revokeAccess(account: string): RevokeOutcome {
    if (typeof account !== 'string' || !ACCOUNT_ID.test(account)) throw new TypeError('revokeAccess needs the account\'s id on the Hub (a decimal number)')
    const text = JSON.stringify({ t: 'revoke-access', account })
    const live = this.serving
    if (live !== undefined) {
      try {
        live.socket.send(text)
        this.log.info(`revoke-access sent for account ${account}`)
        return 'sent'
      } catch {
        // The socket is closing: keep it for the next tunnel.
      }
    }
    if (!this.outbox.includes(text)) this.outbox.push(text)
    this.log.info(`revoke-access for account ${account} kept for the next tunnel`)
    return 'queued'
  }

  /** Leave from this machine (the contract's machine-leave): sent only after tunnel-ready; the
   * Hub answers by closing the tunnel with 1008 machine_left, and that ends the client for
   * good. Without a live tunnel, or when the Hub does not close in time, the tunnel stops. */
  async leave(): Promise<void> {
    if (!this.leaving) {
      this.leaving = true
      const live = this.serving
      if (live !== undefined) {
        const waitMs = this.options.leaveTimeoutMs ?? LEAVE_WAIT_MS
        try {
          live.socket.send(JSON.stringify({ t: 'machine-leave' }))
          this.log.info(`machine-leave sent: waiting for the Hub to close the tunnel (at most ${waitMs} ms)`)
        } catch {
          this.log.warn('machine-leave could not be sent: the tunnel socket is already closed')
        }
        let timer: ReturnType<typeof setTimeout> | undefined
        await Promise.race([live.ended, new Promise<void>((resolve) => {
          timer = setTimeout(resolve, waitMs)
        })])
        clearTimeout(timer)
        if (this.serving === live) this.log.warn(`the Hub did not close the tunnel within ${waitMs} ms of machine-leave: closing it`)
        else this.log.info('the Hub closed the tunnel: this machine left')
      }
    }
    this.stop()
    await this.done
  }

  private async run(): Promise<SessionEnd> {
    let backoff = BACKOFF_START_MS
    for (;;) {
      if (this.stopped || this.leaving) return { kind: 'stopped' }
      const end = await this.session()
      if (this.stopped || this.leaving) return { kind: 'stopped' }
      if (end.kind === 'bad-ticket' || end.kind === 'refused' || end.kind === 'hub-changed' || end.kind === 'revoked') return end
      this.options.onOffline?.(end)
      if (end.kind === 'served') {
        this.log.info(`tunnel ended: ${end.reason}`)
        backoff = BACKOFF_START_MS
      } else if (end.kind === 'failed') {
        this.log.warn(`tunnel: ${end.reason}`)
      }
      this.log.info(`reconnecting the tunnel in ${backoff} ms`)
      await new Promise<void>((resolve) => {
        const timer = setTimeout(resolve, backoff)
        this.wake = () => {
          clearTimeout(timer)
          resolve()
        }
      })
      this.wake = undefined
      backoff = Math.min(backoff * 2, BACKOFF_MAX_MS)
    }
  }

  /** One connection: hello, welcome, machine, tunnel-ready, then the frame loop. */
  private async session(): Promise<SessionEnd> {
    this.options.onConnecting?.()
    this.connections += 1
    let socket: TunnelSocket
    try {
      socket = this.options.socketFactory ? this.options.socketFactory(this.options.hubUrl) : globalSocketFactory(this.options.hubUrl)
    } catch (error) {
      return { kind: 'failed', reason: (error as Error).message }
    }
    this.socket = socket
    socket.binaryType = 'arraybuffer'
    const timeoutMs = this.options.handshakeTimeoutMs ?? 10_000
    const opened = await new Promise<boolean>((resolve) => {
      const timer = setTimeout(() => resolve(false), timeoutMs)
      const finish = (value: boolean) => {
        clearTimeout(timer)
        resolve(value)
      }
      if (socket.readyState === 1) finish(true)
      socket.addEventListener('open', () => finish(true))
      socket.addEventListener('close', () => finish(false))
      socket.addEventListener('error', () => finish(false))
    })
    if (!opened) {
      this.closeSocket(socket)
      return { kind: 'failed', reason: `cannot reach the Hub at ${this.redactor.text(this.options.hubUrl)}` }
    }
    this.log.info(`connected to the Hub at ${this.redactor.text(this.options.hubUrl)}`)

    // The hello of a plugin Host, signed with the device key, advertising the tunnel capability;
    // a gate started with a join ticket carries it next to the signed fields.
    const hello: Record<string, unknown> = { ...this.buildHello(), caps: [CAPABILITY] }
    if (this.options.join !== undefined) hello['join'] = { ticket: this.options.join }
    socket.send(JSON.stringify(hello))
    const welcome = await this.nextText(socket, timeoutMs)
    if (!welcome.ok) return this.handshakeEnd(welcome)
    if (welcome.value['t'] !== 'welcome') {
      const code = typeof welcome.value['code'] === 'string' ? welcome.value['code'] : String(welcome.value['t'])
      return { kind: 'refused', reason: `the Hub refused the hello: ${code}${typeof welcome.value['message'] === 'string' ? ': ' + welcome.value['message'] : ''}` }
    }
    const conn = welcome.value['connId'] === undefined ? '?' : String(welcome.value['connId'])
    this.log.info(`welcomed by the Hub (conn ${conn})`)
    const verdict = this.options.onWelcome ? this.options.onWelcome(welcome.value) : 'ok'
    if (verdict !== 'ok') {
      this.closeSocket(socket, 1000, 'the gate stopped')
      return { kind: verdict, reason: verdict === 'hub-changed' ? 'the Hub that welcomed this machine is not the pinned one; join again' : 'the Hub is not the one this machine joined' }
    }
    socket.send(JSON.stringify(machineMessage(this.options.device.deviceId, this.options.device.name, this.options.capabilities)))
    const ready = await this.nextText(socket, timeoutMs)
    if (!ready.ok) return this.handshakeEnd(ready)
    const parsed = parseConnectionMessage(JSON.stringify(ready.value))
    if (!parsed.ok || parsed.value.t !== 'tunnel-ready') return { kind: 'failed', reason: `the Hub's tunnel-ready is not the contract's shape: ${parsed.ok ? 'not a tunnel-ready' : parsed.error}` }
    const limits = parsed.value
    this.log.info(`tunnel ready (heartbeat ${limits.heartbeatMs} ms, at most ${limits.maxStreams} streams, header ${limits.maxHeaderBytes} bytes, data ${limits.maxDataBytes} bytes, a WebSocket message at most ${maxMessageBytesOf(limits) ?? 'one data frame, no pieces'})`)
    this.options.onReady?.(limits)
    return this.serve(socket, limits)
  }

  private buildHello(): Record<string, unknown> {
    const device = this.options.device
    const fields: HelloAuthFields = { deviceId: device.deviceId, role: 'host', room: HELLO_ROOM }
    const auth: HelloAuth = this.options.helloSigner(fields)
    const hello: Record<string, unknown> = { t: 'hello', role: 'host', deviceId: device.deviceId, name: device.name, room: HELLO_ROOM, pluginVersion: this.options.pluginVersion, auth }
    if (device.dshVersion !== undefined) hello['dshVersion'] = device.dshVersion
    return hello
  }

  /** A handshake wait that ended without its frame: a refused join ticket, a refused hello (the
   * Hub closes with 1008) or a failure to reconnect from. */
  private handshakeEnd(outcome: Exclude<WelcomeOutcome, { ok: true }>): SessionEnd {
    switch (outcome.why) {
      case 'closed': {
        const text = `${outcome.reason} (${outcome.code})`
        if (outcome.code === TRY_AGAIN_LATER && outcome.reason.trimStart().startsWith(STORE_UNAVAILABLE)) return { kind: 'failed', reason: `the Hub could not reach its account store; trying again: ${text}` }
        if (outcome.code === 1008 && outcome.reason.trimStart().startsWith(BAD_JOIN_TICKET)) return { kind: 'bad-ticket', reason: text }
        if (outcome.code === 1008) return { kind: 'refused', reason: `the Hub closed the tunnel: ${text}` }
        return { kind: 'failed', reason: `the Hub closed the tunnel: ${text}` }
      }
      case 'timeout':
        return { kind: 'failed', reason: 'the Hub did not answer the handshake in time' }
      default:
        return { kind: 'failed', reason: this.redactor.text(outcome.message) }
    }
  }

  /** The next text frame, within the limit; a close, an error or the timeout ends the wait. */
  private nextText(socket: TunnelSocket, timeoutMs: number): Promise<WelcomeOutcome> {
    return new Promise((resolve) => {
      let settled = false
      const finish = (outcome: WelcomeOutcome) => {
        if (settled) return
        settled = true
        clearTimeout(timer)
        resolve(outcome)
      }
      const timer = setTimeout(() => finish({ ok: false, why: 'timeout' }), timeoutMs)
      socket.addEventListener('message', (event) => {
        if (settled) return
        if (typeof event.data !== 'string') return
        try {
          const value = JSON.parse(event.data) as unknown
          if (typeof value !== 'object' || value === null || Array.isArray(value)) finish({ ok: false, why: 'json', message: 'the Hub sent text that is not an object' })
          else finish({ ok: true, value: value as Record<string, unknown> })
        } catch (error) {
          finish({ ok: false, why: 'json', message: `the Hub sent text that is not JSON: ${(error as Error).message}` })
        }
      })
      socket.addEventListener('close', (event) => finish({ ok: false, why: 'closed', code: event.code ?? 1006, reason: event.reason ?? 'no reason' }))
      socket.addEventListener('error', (event) => finish({ ok: false, why: 'error', message: `the tunnel socket failed: ${event.message ?? 'unknown error'}` }))
    })
  }

  /** The frame loop until the Hub closes, the heartbeat times out, or the gate stops. */
  private serve(socket: TunnelSocket, ready: TunnelReady): Promise<SessionEnd> {
    const limits = limitsOf(ready)
    let signalEnded: () => void = () => {}
    const live = { socket, ended: new Promise<void>((resolve) => {
      signalEnded = resolve
    }) }
    this.serving = live
    // What was asked while the tunnel was down goes out first.
    for (const text of this.outbox.splice(0)) {
      try {
        socket.send(text)
        this.log.info('a kept revoke-access was sent')
      } catch {
        this.outbox.push(text)
      }
    }
    return new Promise<SessionEnd>((resolve) => {
      let settled = false
      this.lastPongAt = Date.now()
      const end = (result: SessionEnd) => {
        if (settled) return
        settled = true
        if (this.serving === live) this.serving = undefined
        if (heartbeat !== undefined) clearInterval(heartbeat)
        for (const stream of this.streams.values()) {
          stream.aborted = true
          stream.abort()
          stream.inbound.close()
        }
        this.streams.clear()
        resolve(result)
        signalEnded()
      }
      const ctx: StreamCtx = {
        upstream: this.options.upstream,
        limits,
        // Only a Hub that announced it joins data-more pieces (the contract, 2026-12-07).
        maxMessageBytes: maxMessageBytesOf(ready),
        log: this.log,
        send: (frame) => {
          if (settled || this.stopped) return false
          try {
            socket.send(encode(frame))
            return true
          } catch {
            return false
          }
        },
        close: (id, code, message) => ctx.send({ type: 'close', stream: id, reason: closeReason(code, message) }),
        closeText: (reason) => `${reason.message} (${reason.code})`,
      }
      let heartbeat: ReturnType<typeof setInterval> | undefined
      heartbeat = setInterval(() => {
        if (Date.now() - this.lastPongAt > ready.heartbeatMs * 2) {
          end({ kind: 'failed', reason: `no pong from the Hub within two heartbeats (${ready.heartbeatMs * 2} ms)` })
          this.closeSocket(socket)
          return
        }
        ctx.send({ type: 'ping' })
      }, ready.heartbeatMs)
      socket.addEventListener('message', (event) => {
        if (settled) return
        if (typeof event.data === 'string') {
          this.onText(event.data)
          return
        }
        const bytes = event.data instanceof ArrayBuffer ? new Uint8Array(event.data) : undefined
        if (!bytes) return
        const decoded = decodeWithLimits(bytes, limits)
        if (!decoded.ok) {
          this.onRefused(decoded.error, bytes, ctx)
          return
        }
        this.onFrame(decoded.value, ready, ctx)
        if (decoded.value.type === 'pong') this.lastPongAt = Date.now()
      })
      socket.addEventListener('close', (event) => end(this.stopped ? { kind: 'stopped' } : servedEnd(event.code ?? 1006, event.reason ?? 'no reason')))
      socket.addEventListener('error', (event) => end({ kind: 'failed', reason: this.redactor.text(`the tunnel socket failed: ${event.message ?? 'unknown error'}`) }))
      if (this.stopped) end({ kind: 'stopped' })
    })
  }

  /** Text after tunnel-ready: a JSON ping is answered with a JSON pong (a text frame),
   * machine-confirmed and access-revoked are reported, anything else is ignored. */
  private onText(text: string): void {
    if (this.stopped) return
    try {
      const value = JSON.parse(text) as { t?: unknown; grantExpiresAtMs?: unknown; account?: unknown; name?: unknown }
      if (!value || typeof value !== 'object') return
      if (value.t === 'ping') {
        this.socket?.send('{"t":"pong"}')
        return
      }
      if (value.t === 'machine-confirmed') {
        const expires = value.grantExpiresAtMs
        if (expires === null || (typeof expires === 'number' && Number.isFinite(expires) && expires >= 0)) {
          this.log.info(`the Hub confirmed the join (grant ${expires === null ? 'never expires' : 'expires at ' + new Date(expires).toISOString()})`)
          this.options.onConfirmed?.({ grantExpiresAtMs: expires })
        } else {
          this.log.warn('machine-confirmed without a grantExpiresAtMs: ignored')
        }
        return
      }
      if (value.t === 'access-revoked') {
        if (typeof value.account === 'string' && ACCOUNT_ID.test(value.account) && typeof value.name === 'string') {
          this.log.info(`the Hub revoked the access of account ${value.account} to this machine`)
          this.options.onAccessRevoked?.({ account: value.account, name: value.name })
        } else {
          this.log.warn('access-revoked without an account id and a name: ignored')
        }
      }
    } catch {
      // Not JSON: the contract says text after tunnel-ready is ignored.
    }
  }

  /** A frame over a limit closes the stream it names; any other refusal is ignored. */
  private onRefused(error: DecodeError, bytes: Uint8Array, ctx: StreamCtx): void {
    const header = peek(bytes)
    if (error.kind !== 'limit' || !header.ok || header.value.type === 'ping' || header.value.type === 'pong' || !Number.isInteger(header.value.stream) || header.value.stream < 1) {
      this.log.warn(`the Hub sent a frame the codec refused; ignored: ${decodeErrorText(error)}`)
      return
    }
    const payloadLimited = header.value.type === 'data' || header.value.type === 'data-more'
    const which = payloadLimited ? 'maxDataBytes' : 'maxHeaderBytes'
    const max = payloadLimited ? ctx.limits.maxDataBytes : ctx.limits.maxHeaderBytes
    ctx.close(header.value.stream, 'limit', `${header.value.type} over ${which} ${max}`)
    this.dropStream(header.value.stream)
  }

  private onFrame(frame: Frame, ready: TunnelReady, ctx: StreamCtx): void {
    switch (frame.type) {
      case 'ping':
        ctx.send({ type: 'pong' })
        return
      case 'pong':
        return
      case 'head':
        this.log.warn(`the Hub sent a head on the tunnel; ignored`)
        return
      case 'open':
        this.openStream(frame.stream, frame.request, ready, ctx)
        return
      default:
        break
    }
    const stream = this.streams.get(frame.stream)
    if (stream === undefined) return
    if (!stream.aborted) stream.inbound.push(frame)
  }

  private lastPongAt = 0

  private openStream(id: number, request: OpenRequest, ready: TunnelReady, ctx: StreamCtx): void {
    if (this.streams.has(id)) {
      this.log.warn(`the Hub opened stream ${id} twice; the second open is ignored`)
      return
    }
    if (this.streams.size >= ready.maxStreams) {
      ctx.close(id, 'limit', `over maxStreams ${ready.maxStreams}`)
      return
    }
    const stream: LiveStream = { inbound: new AsyncQueue(), aborted: false, abort() { this.aborted = true } }
    this.streams.set(id, stream)
    const task = isWebsocketUpgrade(request.headers) ? serveWebSocketStream(ctx, id, request, stream) : serveHttpStream(ctx, id, request, stream)
    void task.then(
      () => this.finishStream(id, stream),
      (error: unknown) => {
        this.log.warn(`stream ${id} ended with an error: ${(error as Error).message}`)
        this.finishStream(id, stream)
      },
    )
  }

  private finishStream(id: number, stream: LiveStream): void {
    if (this.streams.get(id) === stream) this.streams.delete(id)
    stream.inbound.close()
  }

  private dropStream(id: number): void {
    const stream = this.streams.get(id)
    if (!stream) return
    stream.aborted = true
    stream.abort()
    this.streams.delete(id)
    stream.inbound.close()
  }

  private closeSocket(socket: TunnelSocket, code = 1000, reason = ''): void {
    try {
      socket.close(code, reason)
    } catch {
      // Already closed.
    }
  }
}

/** How the Hub's close of a served tunnel ends the session: 1008 machine_revoked, or a
 * machine_left the gate did not ask for (leave() ends as stopped before this is read), means
 * this machine is no longer registered on the Hub: terminal. Anything else reconnects. */
function servedEnd(code: number, reason: string): SessionEnd {
  const text = `${reason} (${code})`
  const start = reason.trimStart()
  if (code === 1008 && (start.startsWith(MACHINE_REVOKED) || start.startsWith(MACHINE_LEFT))) return { kind: 'revoked', reason: `the Hub removed this machine: ${text}` }
  return { kind: 'served', reason: `the Hub closed the tunnel: ${text}` }
}
