// The plugin's entry point: startGate resolves the Hub (a /tunnel url, the Hub's add-machine
// link, or a ticket with hubWs), checks the pinned /tunnel url before any connection, loads or
// creates the device key, merges the name into the shared machine.json, and runs the tunnel
// client with the loopback credential the plugin chose. The states: idle -> connecting ->
// joined (tunnel-ready) -> offline (the session ended; connecting again after the backoff);
// bad-ticket, hub-changed, revoked and stopped end the gate. revoked: the Hub removed this
// machine (1008 machine_revoked), so the Hub pin and the device key are deleted here. Nothing a handler receives carries the
// ticket, the token or the cookie: every line goes through the shared redactor.
import { createHelloSigner } from '@dsh-remote-computer/client-ts/shared/hello-auth'
import { loadOrCreateDeviceKey } from './device-key.js'
import { forgetHub, readHubPin, readMachine, writeHubPin, writeMachine } from './machine.js'
import { matchCode } from './match-code.js'
import { isLoopbackHost, parseJoinLink, tunnelUrl, type JoinLink } from './join.js'
import { sharedRedactor, type Logger } from './log.js'
import type { LoopbackAuth } from './loopback-auth.js'
import { Upstream } from './upstream.js'
import { TunnelClient, type AccessRevokedInfo, type RevokeOutcome, type SessionEnd } from './tunnel.js'
import type { Listener } from './token.js'

/** This package's version, as the hello's pluginVersion reports it. */
export const GATE_VERSION = '0.1.0'

export type GateState = 'idle' | 'connecting' | 'joined' | 'bad-ticket' | 'hub-changed' | 'revoked' | 'offline' | 'stopped'

export type { AccessRevokedInfo, RevokeOutcome }

/** What startGate returns. revokeAccess answers 'not-running' once the gate has ended. */
export interface GateHandle {
  state: GateState
  stop(): Promise<void>
  leave(): Promise<void>
  revokeAccess(account: string): RevokeOutcome | 'not-running'
}

export interface GateEvents {
  state(s: GateState, detail?: string): void
  joined(info: { machineId: string; name: string; matchCode: string }): void
  /** The Hub confirmed this machine's join (its text frame machine-confirmed); the grant
   * expires at grantExpiresAtMs (epoch ms) or never. Reported on every tunnel-ready it follows;
   * never without a join ticket. */
  confirmed(info: { grantExpiresAtMs: number | null }): void
  /** The Hub's access-revoked: the account no longer has access to this machine (revoked on
   * the Hub, or by revokeAccess). */
  accessRevoked?(info: AccessRevokedInfo): void
  log(line: string): void
}

export interface GateOptions {
  /** ws(s)://hub/tunnel, or http(s)://hub/add#ticket=..., or a bare ticket (then hubWs, or the hub the plugin remembers, is needed). */
  hub: string
  /** The explicit /tunnel url when hub is a bare ticket. */
  hubWs?: string
  /** Created if missing; the device key, the Hub pin and the machine record live here. */
  deviceKeyDir: string
  /** The machine's display name (announced again on every reconnect). */
  name: string
  /** The ticket: a code, the Hub's link, or pasted text around it; undefined = no join. */
  join?: string
  /** http://127.0.0.1:<port> of this DSH's official listener. */
  upstream: string
  /** How loopback requests authenticate: loopbackAuth.token(...) or loopbackAuth.header(...). */
  loopback: LoopbackAuth
  /** Reserved for a signed Hub welcome (not checked today: the welcome is unsigned); the pin
   * today is the /tunnel url this machine joined, in <deviceKeyDir>/hub-pin.json. */
  pin?: { hubKeyId?: string }
  /** Diagnostics; never the ticket, the token or the cookie. */
  log?(line: string): void
}

/** What the options resolve to. */
export interface ResolvedHub {
  ticket: string | undefined
  /** Normalized: ws(s)://host[:port]/tunnel. */
  hubWs: string
  /** Reserved (pin.hubKeyId, else the link's hub parameter). */
  hubKeyId: string | undefined
}

function linkOf(text: string): JoinLink | undefined {
  const parsed = parseJoinLink(text)
  return parsed.ok ? parsed.value : undefined
}

/** Resolve the Hub from the options and what the plugin remembers; throws TypeError on a hub
 * that names neither a tunnel nor a ticket. */
export function resolveHub(opts: Pick<GateOptions, 'hub' | 'hubWs' | 'join' | 'pin'>, remembered: { hub?: string } = {}): ResolvedHub {
  const parsedJoin = opts.join === undefined ? undefined : parseJoinLink(opts.join)
  if (parsedJoin !== undefined && !parsedJoin.ok) throw new TypeError(`options.join is not a join link: ${parsedJoin.error}`)
  const joinLink = parsedJoin === undefined ? undefined : parsedJoin.ok ? parsedJoin.value : undefined
  const hubLink = linkOf(opts.hub)
  const ticket = joinLink?.ticket ?? hubLink?.ticket
  const candidate = opts.hubWs ?? joinLink?.hubWs ?? hubLink?.hubWs ?? (/^wss?:\/\//i.test(opts.hub.trim()) ? opts.hub : undefined) ?? (ticket !== undefined ? remembered.hub : undefined)
  if (!candidate) throw new TypeError('options.hub must be a /tunnel url, the Hub\'s add-machine link, or a ticket with options.hubWs (or a remembered hub)')
  const url = tunnelUrl(candidate)
  if (!url.ok) throw new TypeError(`the Hub url is not usable: ${url.error}`)
  return {
    ticket,
    hubWs: url.value,
    hubKeyId: opts.pin?.hubKeyId ?? joinLink?.hubKeyId ?? hubLink?.hubKeyId,
  }
}

/** The loopback listener of options.upstream: http on a loopback host only. */
export function loopbackOf(upstream: string): Listener {
  let url: URL
  try {
    url = new URL(upstream)
  } catch {
    throw new TypeError(`options.upstream is not a url: ${JSON.stringify(upstream)}`)
  }
  if (url.protocol !== 'http:') throw new TypeError('options.upstream must be http:// (the loopback listener)')
  if (!isLoopbackHost(url.hostname)) throw new TypeError('options.upstream must name a loopback host')
  if (url.pathname !== '/' && url.pathname !== '') throw new TypeError('options.upstream must be an origin, without a path')
  const port = Number(url.port || '80')
  if (!Number.isInteger(port) || port < 1 || port > 65535) throw new TypeError('options.upstream has no valid port')
  return { host: url.hostname, port }
}

/** Take a join link apart: trims, accepts the Hub's url with #ticket=..., a bare code, or pasted
 * text around either; throws TypeError on garbage. */
export function parseJoin(input: string): { ticket: string; hubWs?: string; hubKeyId?: string } {
  if (typeof input !== 'string') throw new TypeError('parseJoin needs a string')
  const parsed = parseJoinLink(input)
  if (!parsed.ok) throw new TypeError(parsed.error)
  const link = parsed.value
  const out: { ticket: string; hubWs?: string; hubKeyId?: string } = { ticket: link.ticket }
  if (link.hubWs !== undefined) out.hubWs = link.hubWs
  if (link.hubKeyId !== undefined) out.hubKeyId = link.hubKeyId
  return out
}

/** Start the gate. Throws TypeError synchronously on options that cannot work; a pinned Hub
 * that differs from the resolved one ends at once in 'hub-changed' without connecting. */
export function startGate(opts: GateOptions, events: GateEvents): GateHandle {
  if (typeof opts?.hub !== 'string' || !opts.hub.trim()) throw new TypeError('options.hub is required')
  if (typeof opts.deviceKeyDir !== 'string' || !opts.deviceKeyDir) throw new TypeError('options.deviceKeyDir is required')
  if (typeof opts.name !== 'string' || !opts.name.trim()) throw new TypeError('options.name is required')
  if (!opts.loopback || typeof opts.loopback.decorate !== 'function') throw new TypeError('options.loopback is required (loopbackAuth.token or loopbackAuth.header)')
  const of = loopbackOf(opts.upstream)
  const dir = opts.deviceKeyDir
  const remembered = readMachine(dir)
  const hub = resolveHub(opts, remembered)
  const gate: GateHandle = { state: 'idle', stop: () => Promise.resolve(), leave: () => Promise.resolve(), revokeAccess: () => 'not-running' }
  const log: Logger = {
    info: (message) => deliver(() => events.log(sharedRedactor.text(message))),
    warn: (message) => deliver(() => events.log('warning: ' + sharedRedactor.text(message))),
  }
  function deliver(emit: () => void): void {
    try {
      emit()
    } catch {
      // A handler that throws must not end the gate.
    }
  }
  let finalState = false
  function setState(state: GateState, detail?: string): void {
    gate.state = state
    deliver(() => events.state(state, detail === undefined ? undefined : sharedRedactor.text(detail)))
  }
  if (hub.ticket !== undefined) sharedRedactor.hide(hub.ticket)
  const device = loadOrCreateDeviceKey(dir)
  log.info(`device ${device.deviceId} (key file ${device.file})`)

  // The gate's name goes into machine.json only while the plugin has set none. A `room` that an
  // earlier release wrote there stays as it is and is read by nobody: the Hub has no Rooms since
  // 2026-12-05, and every hello names the fixed HELLO_ROOM.
  if (remembered?.name === undefined) writeMachine(dir, { name: opts.name })

  // The pin: the /tunnel url of the Hub this machine joined. Another Hub is a changed Hub: the
  // user must join again; nothing connects. pin.hubKeyId is reserved for a signed welcome.
  const pin = readHubPin(dir)
  if (pin !== undefined && pin.hubWs !== hub.hubWs) {
    log.warn(`the Hub ${hub.hubWs} is not the one this machine joined (${pin.hubWs}); join again`)
    setState('hub-changed', `the Hub ${hub.hubWs} is not the pinned ${pin.hubWs}; join again`)
    finalState = true
    gate.stop = async () => {}
    gate.leave = async () => {}
    return gate
  }
  const upstream = new Upstream(of, opts.loopback, log, sharedRedactor)
  let attempts = 0
  const client = new TunnelClient({
    hubUrl: hub.hubWs,
    device: { deviceId: device.deviceId, name: opts.name },
    helloSigner: createHelloSigner(device.signSk),
    // The hello's pluginVersion names what signed in: this gate (the plugin bundles it).
    pluginVersion: 'drc-gate/' + GATE_VERSION,
    capabilities: { 'page-tunnel': '0' },
    join: hub.ticket,
    upstream,
    log,
    redactor: sharedRedactor,
    onConnecting: () => {
      attempts += 1
      setState('connecting', attempts === 1 ? (hub.ticket !== undefined ? 'joining the Hub with a ticket' : 'connecting to the Hub') : 'reconnecting to the Hub')
    },
    onOffline: (end) => setState('offline', 'reason' in end ? end.reason : end.kind),
    onConfirmed: (info) => {
      if (hub.ticket === undefined) {
        // The contract sends it for a join; this machine did not join with a ticket.
        log.info('machine-confirmed from the Hub without a join: ignored')
        return
      }
      deliver(() => events.confirmed?.(info))
    },
    onAccessRevoked: (info) => deliver(() => events.accessRevoked?.(info)),
    onReady: () => {
      // The pin is written after a join, and after the first connection of a machine that has none.
      if (hub.ticket !== undefined || readHubPin(dir) === undefined) writeHubPin(dir, hub.hubWs)
      setState('joined', hub.ticket !== undefined ? 'joined with a ticket' : 'tunnel ready')
      deliver(() => events.joined({ machineId: device.deviceId, name: opts.name, matchCode: hub.ticket === undefined ? '' : matchCode(hub.ticket, device.signPk) }))
    },
  })
  const running = client
  let ended = false
  void running.done.then((end: SessionEnd) => {
    ended = true
    upstream.dispose()
    switch (end.kind) {
      case 'revoked':
        // The machine is no longer on the Hub: its pin and key mean nothing there now.
        finalState = true
        try {
          forgetHub(dir)
          log.info('the Hub removed this machine: the Hub pin and the device key were deleted')
        } catch (error) {
          log.warn(`the Hub removed this machine, but its files could not be deleted: ${(error as Error).message}`)
        }
        setState('revoked', end.reason)
        return
      case 'bad-ticket':
        finalState = true
        setState('bad-ticket', end.reason)
        return
      case 'hub-changed':
        finalState = true
        setState('hub-changed', end.reason)
        return
      case 'stopped':
        setState('stopped')
        return
      default:
        // A refused hello ends the client for good too: the machine is offline until the plugin restarts the gate.
        setState('offline', end.reason)
        return
    }
  })
  // stop() leaves a final state the user must act on (bad-ticket, hub-changed) in place.
  gate.stop = async () => {
    running.stop()
    await running.done
    if (!finalState) setState('stopped')
  }
  // Leave from this machine: machine-leave, the Hub's close (or 5 s), then stopped. A final
  // state the user must act on stays, as with stop().
  gate.leave = async () => {
    await running.leave()
    if (!finalState && gate.state !== 'stopped') setState('stopped')
  }
  gate.revokeAccess = (account) => (ended ? 'not-running' : running.revokeAccess(account))
  return gate
}
