import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import type { HubPin } from '../shared/status.js'

/**
 * What the plugin keeps next to the device key, in the plugin's directory under the DSH data
 * directory. Every file is small JSON written atomically (a temp file renamed over the old
 * one, owner-only mode where the OS honours it).
 *
 *   identity.json     the device key: created and read by the gate library (packages/drc-gate/src/device-key.ts); the plugin only deletes it on leave
 *   hub-pin.json      the Hub this machine joined (written here after a join, compared before every start)
 *   pending-join.json the link the user pasted, waiting for the join; removed once joined (the ticket is single-use)
 *   machine.json      the plugin's runtime name and Hub: both writers (the gate sets a missing name) merge into the file and never replace it
 */
export const DEVICE_KEY_FILE = 'identity.json'
export const HUB_PIN_FILE = 'hub-pin.json'
export const PENDING_JOIN_FILE = 'pending-join.json'
export const MACHINE_FILE = 'machine.json'

/** A join waiting to happen: what the pasted link said. */
export interface PendingJoin {
  /** The ticket itself (never echoed to the page or a log). */
  ticket: string
  /** The /tunnel URL the link named, when it was a URL. */
  hubWs?: string
  savedAt: number
}

/**
 * machine.json as the two writers leave it (packages/drc-gate/src/machine.ts merges the same way):
 * the plugin owns `name` (the runtime name) and `hub` (the /tunnel URL this machine joined, so
 * the gate can resolve a bare ticket later); the gate sets `name` only while it is missing. The
 * `room` an earlier release wrote stays in the file and is read by nobody (the Hub has no Rooms
 * since 2026-12-05).
 */
export interface MachineRecord {
  name?: string
  hub?: string
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function readJson(file: string): unknown {
  try {
    return JSON.parse(readFileSync(file, 'utf8')) as unknown
  } catch {
    return undefined
  }
}

function writeJson(file: string, value: unknown): void {
  mkdirSync(dirname(file), { recursive: true })
  const tmp = file + '.tmp-' + process.pid
  try {
    writeFileSync(tmp, JSON.stringify(value, null, 2) + '\n', { mode: 0o600 })
    renameSync(tmp, file)
  } catch (error) {
    try {
      rmSync(tmp, { force: true })
    } catch {
      /* nothing to clean */
    }
    throw error
  }
}

function remove(file: string): void {
  rmSync(file, { force: true })
}

export class PluginFiles {
  constructor(readonly dir: string) {}

  private at(name: string): string {
    return join(this.dir, name)
  }

  /** The pending join, when a valid one is saved. */
  readPendingJoin(): PendingJoin | undefined {
    const value = readJson(this.at(PENDING_JOIN_FILE))
    if (!isObject(value) || typeof value['ticket'] !== 'string' || !value['ticket']) return undefined
    const hubWs = typeof value['hubWs'] === 'string' && value['hubWs'] ? value['hubWs'] : undefined
    // A file of an earlier release may also carry `room`: the Hub has no Rooms since
    // 2026-12-05, so it is not read.
    return { ticket: value['ticket'], ...(hubWs === undefined ? {} : { hubWs }), savedAt: typeof value['savedAt'] === 'number' ? value['savedAt'] : 0 }
  }

  writePendingJoin(pending: PendingJoin): void {
    writeJson(this.at(PENDING_JOIN_FILE), pending)
  }

  /** Forget the pending link (joined, refused, or the user left). */
  clearPendingJoin(): void {
    remove(this.at(PENDING_JOIN_FILE))
  }

  /** machine.json as it is: only the string fields the two writers own. */
  readMachine(): MachineRecord {
    const value = readJson(this.at(MACHINE_FILE))
    if (!isObject(value)) return {}
    const name = typeof value['name'] === 'string' && value['name'] ? value['name'] : undefined
    const hub = typeof value['hub'] === 'string' && value['hub'] ? value['hub'] : undefined
    return { ...(name === undefined ? {} : { name }), ...(hub === undefined ? {} : { hub }) }
  }

  /**
   * Merge the given keys into machine.json, keeping every key the other writer owns; a null
   * value removes its key. The gate library writes the same file (a missing name), so a
   * replace here would lose one side's facts. `room` can only be removed: it is the key an
   * earlier release wrote, and leave takes it away with the Hub.
   */
  updateMachine(patch: { name?: string | null; hub?: string | null; room?: null }): MachineRecord {
    const current = readJson(this.at(MACHINE_FILE))
    const next: Record<string, unknown> = { ...(isObject(current) ? current : {}) }
    for (const key of ['name', 'hub', 'room'] as const) {
      const value = patch[key]
      if (value === null) delete next[key]
      else if (typeof value === 'string' && value) next[key] = value
    }
    writeJson(this.at(MACHINE_FILE), next)
    return this.readMachine()
  }

  /** The Hub this machine joined, when it has one. */
  readHubPin(): HubPin | undefined {
    const value = readJson(this.at(HUB_PIN_FILE))
    if (!isObject(value) || typeof value['hubWs'] !== 'string' || !value['hubWs']) return undefined
    const pin: HubPin = { hubWs: value['hubWs'], origin: typeof value['origin'] === 'string' && value['origin'] ? value['origin'] : '' }
    if (typeof value['pinnedAt'] === 'number') pin.pinnedAt = value['pinnedAt']
    if (typeof value['hubKeyId'] === 'string' && value['hubKeyId']) pin.hubKeyId = value['hubKeyId']
    return pin
  }

  /**
   * Remember the Hub this machine joined; the other keys of the file stay. pinnedAt is the
   * time of the first pin of THAT Hub: re-pinning the same Hub (every reconnect lands here)
   * keeps it, another Hub starts a new one.
   */
  writeHubPin(pin: HubPin): void {
    const current = readJson(this.at(HUB_PIN_FILE))
    const before: Record<string, unknown> = isObject(current) ? current : {}
    const sameHub = before['hubWs'] === pin.hubWs && typeof before['pinnedAt'] === 'number'
    const pinnedAt = pin.pinnedAt ?? (sameHub ? (before['pinnedAt'] as number) : Date.now())
    writeJson(this.at(HUB_PIN_FILE), { ...before, ...pin, pinnedAt })
  }

  clearHubPin(): void {
    remove(this.at(HUB_PIN_FILE))
  }

  /**
   * Leave: the device key, the Hub pin and the pending link go (the next join makes a new
   * key and may name another Hub); the Hub goes with it, and so does the `room` an earlier
   * release wrote; the name stays, it is the user's preference for this machine.
   */
  leave(): void {
    remove(this.at(DEVICE_KEY_FILE))
    remove(this.at(HUB_PIN_FILE))
    remove(this.at(PENDING_JOIN_FILE))
    this.updateMachine({ hub: null, room: null })
  }
}
