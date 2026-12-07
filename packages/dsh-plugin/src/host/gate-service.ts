import { hostname } from 'node:os'
import { startGate as startLibraryGate, type GateEvents, type GateOptions, type GateState, type LoopbackAuth } from '@dsh-remote-computer/gate'
import { GATE_STATES, REVOKED_ACCESS_MAX, originOf, pinVerdict, plainTextHub, tunnelOf, type PluginState, type RevokedAccess } from '../shared/status.js'
import type { DshLogger } from './dsh-types.js'
import { StatusModel } from './status.js'
import type { PluginFiles } from './state-files.js'

// The library's state union and the page's mirror must agree in both directions: the mirror's
// names are library states, and a library state the mirror lacks fails the second line.
const mirrorStates: readonly GateState[] = GATE_STATES
const libraryStates: readonly (typeof GATE_STATES)[number][] = [] as GateState[]
void mirrorStates
void libraryStates

export type StartGate = typeof startLibraryGate

/** The Hub a start uses when no pending link names one: the configured address, else the Hub this machine joined ('' when none). */
export function configuredOrJoinedHub(configHubUrl: string, files: Pick<PluginFiles, 'readMachine' | 'readHubPin'>): string {
  return configHubUrl || files.readMachine().hub || files.readHubPin()?.hubWs || ''
}

/** What the page's actions re-apply: the Hub address and the name of the row config. */
export interface GateConfig {
  hubUrl: string
  machineName: string
}

export interface GateServiceOptions {
  files: PluginFiles
  /** The loopback URL of this DSH's web page (ctx.webServer.getOrigin()). */
  upstream: string
  /** How the gate's loopback requests authenticate: the private header. */
  loopback: LoopbackAuth
  log: DshLogger
  /** The library's startGate; a test hands in a double. */
  startGate?: StartGate
}

/**
 * The gate's life in this Host: one library gate at a time, (re)started for the row config
 * and the page's actions, with the Hub pin decided here. Every start reads the files anew
 * (the pending link, the saved name, the pin), so a restart - a join, a rename, a re-apply
 * of the row config - is the same code path as the first start after a Host boot.
 *
 * The start order: a pending link's Hub, else the configured address, else the pinned Hub.
 * A machine with a pin connects to that Hub only: another address is the 'hub-changed'
 * refusal and no connection at all. The pin is written once the Hub welcomed the machine.
 * The library's 'revoked' (the Hub removed this machine) deletes the files as Leave does.
 */
export class GateService {
  readonly status: StatusModel
  private handle: ReturnType<StartGate> | undefined
  private chain: Promise<void> = Promise.resolve()
  private hub = ''
  private name = ''
  private matchCode: string | undefined
  private machineId: string | undefined
  /** undefined while a fresh join waits for the Hub's confirmation; then the grant's end (null = never). */
  private grantExpiresAtMs: number | null | undefined
  /** The Hub's access-revoked notices, oldest first (at most REVOKED_ACCESS_MAX). */
  private revokedAccess: RevokedAccess[] = []
  private readonly secrets: string[] = []
  private readonly start: StartGate

  constructor(private readonly options: GateServiceOptions) {
    this.start = options.startGate ?? startLibraryGate
    this.status = new StatusModel({ state: 'idle', hubUrl: '', machineName: '' })
  }

  /** A value no log line of this service may ever carry (the header secret). */
  hide(secret: string): void {
    this.secrets.push(secret)
  }

  /** The name announced to the Hub: the saved runtime name (the page rename), else the configured
   * default, else the host name. The page owns the name; the config is only a default. */
  effectiveName(machineName: string): string {
    return this.options.files.readMachine().name || machineName || hostname()
  }

  /** The Hub address a start uses now: a pending link's Hub, else the configured address, else the Hub this machine joined ('' when none). */
  effectiveHub(configHubUrl: string): string {
    const files = this.options.files
    return files.readPendingJoin()?.hubWs || configuredOrJoinedHub(configHubUrl, files)
  }

  /** (Re)start the gate for the config: resolves once the previous gate has stopped and the new one runs, or was refused with a state. */
  configure(config: GateConfig): Promise<void> {
    return this.enqueue(() => this.restart(config))
  }

  /** Stop the gate; the files stay (the page's Leave deletes them). `hub` is the address the next start would use ('' = none). */
  stop(state: GateState = 'stopped', hub = ''): Promise<void> {
    return this.enqueue(async () => {
      await this.stopHandle()
      this.hub = hub
      this.matchCode = undefined
      this.machineId = undefined
      this.grantExpiresAtMs = undefined
      this.publish(state)
    })
  }

  /**
   * Leave the Hub from this machine: the gate tells the Hub (machine-leave) and waits for
   * its close before it stops, so the Hub forgets this machine's grants and allowlist row.
   * The files stay; the Leave route deletes them right after.
   */
  leave(hub = ''): Promise<void> {
    return this.enqueue(async () => {
      const handle = this.handle
      this.handle = undefined
      if (handle !== undefined) {
        try {
          await handle.leave()
        } catch (error) {
          // The Hub was not told (no tunnel, no answer in time): forget it here anyway, after a plain stop.
          this.logLine('gate leave failed: ' + String((error as Error)?.message ?? error) + '; stopping instead')
          await handle.stop().catch(() => {})
        }
      }
      this.hub = hub
      this.matchCode = undefined
      this.machineId = undefined
      this.grantExpiresAtMs = undefined
      this.revokedAccess = []
      this.publish('idle')
      this.logLine('gate idle: left the Hub (machine-leave sent, the gate stopped)')
    })
  }

  private async restart(config: GateConfig): Promise<void> {
    await this.stopHandle()
    this.matchCode = undefined
    this.machineId = undefined
    this.grantExpiresAtMs = undefined
    const files = this.options.files
    const pending = files.readPendingJoin()
    const hub = this.effectiveHub(config.hubUrl)
    this.hub = hub
    this.name = this.effectiveName(config.machineName)
    this.status.set({ machineName: config.machineName })
    if (!hub) {
      // No Hub to dial. A pasted bare code without an address is a link that cannot be used.
      if (pending) {
        files.clearPendingJoin()
        this.publish('bad-ticket', 'the link names no Hub: paste the whole add-machine link')
        this.logLine('gate bad-ticket: a bare ticket with no Hub address')
      } else {
        this.publish('idle')
        this.logLine('gate idle: no Hub address')
      }
      return
    }
    const tunnel = tunnelOf(hub)
    if (tunnel === undefined) {
      this.publish('idle', 'the Hub address is not a ws://, wss://, http:// or https:// address')
      this.logLine('gate idle: the Hub address names no Hub')
      return
    }
    const plain = plainTextHub(hub)
    if (plain !== undefined) {
      this.publish('idle', plain)
      this.logLine('gate idle: a Hub on another machine without TLS')
      return
    }
    // From here on the status shows the address the gate dials: the canonical /tunnel URL.
    this.hub = tunnel
    const pin = files.readHubPin()
    if (pinVerdict(pin, hub) === 'changed') {
      // The link is for another Hub than the one this machine belongs to: it can never be used here, so it is spent here too.
      files.clearPendingJoin()
      this.publish('hub-changed', 'the Hub ' + tunnel + ' is not the one this machine joined (' + (pin?.hubWs ?? 'unknown') + '); leave and join again with a new link')
      this.logLine('gate hub-changed: ' + tunnel + ' is not the pinned Hub ' + (pin?.hubWs ?? '?'))
      return
    }
    // No matching code before the gate joined: it binds the ticket and the device key the Hub
    // received (Q5 of the 2026-12-04 flow review), and the library reports it with the join.
    const join = pending?.ticket
    const gateOptions: GateOptions = {
      hub: tunnel,
      deviceKeyDir: files.dir,
      name: this.name,
      ...(join === undefined ? {} : { join }),
      upstream: this.options.upstream,
      loopback: this.options.loopback,
      log: (line) => this.logLine(line),
    }
    try {
      this.handle = this.start(gateOptions, this.events)
    } catch (error) {
      this.publish('idle', 'the gate could not start: ' + String((error as Error)?.message ?? error))
      this.logLine('gate could not start: ' + String((error as Error)?.message ?? error))
      return
    }
    this.publish(this.handle.state)
    this.logLine('gate ' + this.handle.state + ' (' + tunnel + (join === undefined ? '' : ', joining') + ', as ' + this.name + ')')
  }

  private async stopHandle(): Promise<void> {
    const handle = this.handle
    this.handle = undefined
    if (handle === undefined) return
    try {
      await handle.stop()
    } catch (error) {
      this.logLine('gate stop failed: ' + String((error as Error)?.message ?? error))
    }
  }

  private enqueue(task: () => Promise<void>): Promise<void> {
    const run = this.chain.then(task, task)
    this.chain = run.catch(() => {})
    return run
  }

  /** Rebuild the status document from the current facts; the pin is read, so a Leave shows at once. */
  private publish(state: PluginState, detail?: string): void {
    this.status.set({
      state,
      detail,
      hubUrl: this.hub,
      hubOrigin: originOf(this.hub),
      name: this.name,
      matchCode: this.matchCode,
      machineId: this.machineId,
      pinnedHubWs: this.options.files.readHubPin()?.hubWs,
      // undefined deletes the key (a cleared fact); null is a value (the grant never expires).
      grantExpiresAtMs: this.grantExpiresAtMs,
      revokedAccess: this.revokedAccess.length === 0 ? undefined : [...this.revokedAccess],
    })
  }

  private readonly events: GateEvents = {
    state: (state, detail) => {
      if (state === 'bad-ticket' || state === 'hub-changed') {
        // The link is spent or refused for good: a later start must not try it again, and its code means nothing now.
        this.options.files.clearPendingJoin()
        this.matchCode = undefined
      }
      if (state === 'revoked') {
        // The Hub removed this machine: the library deleted its pin and key; the plugin's files go as on Leave.
        this.forgetMachine()
      }
      this.publish(state, detail)
      // One line per state change; the library's detail never carries the ticket, and the header value is scrubbed here.
      this.logLine('gate ' + state + (detail ? ': ' + detail : ''))
    },
    joined: (info) => {
      this.machineId = info.machineId
      if (info.matchCode) {
        // A join on a link: the Hub lists the machine and grants nothing until the code is confirmed there.
        this.matchCode = info.matchCode
        this.grantExpiresAtMs = undefined
      }
      const tunnel = tunnelOf(this.hub)
      if (tunnel !== undefined) {
        // The pin: the Hub this machine belongs to from now on (the gate library writes the same file; the origin is for the page).
        this.options.files.writeHubPin({ hubWs: tunnel, origin: originOf(this.hub) ?? '' })
        this.options.files.updateMachine({ hub: tunnel })
      }
      // The ticket is single-use: once the Hub took it, the link is spent and must not be tried again.
      this.options.files.clearPendingJoin()
      this.publish('joined')
      this.logLine('joined the Hub as ' + info.name + ' (' + info.machineId + ')' + (this.matchCode === undefined ? '' : ', waiting for the Hub to confirm the code'))
    },
    confirmed: (info) => {
      this.grantExpiresAtMs = info.grantExpiresAtMs
      this.publish('joined')
      this.logLine('the Hub confirmed this machine; its grant ' + (info.grantExpiresAtMs === null ? 'never expires' : 'expires ' + new Date(info.grantExpiresAtMs).toISOString()))
    },
    accessRevoked: (info) => {
      this.revokedAccess = [...this.revokedAccess, { account: info.account, name: info.name, at: Date.now() }].slice(-REVOKED_ACCESS_MAX)
      this.status.set({ revokedAccess: [...this.revokedAccess] })
      this.logLine('the Hub removed the access of ' + JSON.stringify(info.name) + ' (account ' + info.account + ') to this machine')
    },
    log: (line) => this.logLine(line),
  }

  /** The machine is no longer on its Hub: the device key, the pin, the pending link and the Hub go; the name stays. */
  private forgetMachine(): void {
    try {
      this.options.files.leave()
    } catch (error) {
      this.logLine('the files could not be deleted: ' + String((error as Error)?.message ?? error))
    }
    this.matchCode = undefined
    this.machineId = undefined
    this.grantExpiresAtMs = undefined
  }

  private logLine(line: string): void {
    let text = line
    for (const secret of this.secrets) if (secret) text = text.split(secret).join('<redacted>')
    this.options.log.info(text)
  }
}
