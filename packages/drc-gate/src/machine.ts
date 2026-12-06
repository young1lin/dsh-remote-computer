// What the gate remembers between runs, next to the device key. machine.json is a document the
// plugin and the gate share: the gate sets `name` only while the plugin has not set one; the
// plugin owns `name` (the runtime name) and `hub` (the /tunnel URL the machine joined). Every
// write merges into the document as it is on disk and never replaces it, so a key of an earlier
// release (its `room`, unused since the Hub dropped Rooms on 2026-12-05) stays untouched.
// hub-pin.json is the /tunnel URL of the Hub this machine joined: a later start that resolves to
// another Hub is 'hub-changed' and connects nowhere (the Hub's welcome is unsigned today;
// pin.hubKeyId is reserved for a signed one).
import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

export interface MachineRecord {
  name?: string
  hub?: string
  [key: string]: unknown
}

export interface HubPin {
  /** The /tunnel URL of the Hub this machine joined. */
  hubWs: string
  pinnedAt: number
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function write(file: string, value: unknown): void {
  mkdirSync(dirname(file), { recursive: true })
  const tmp = file + '.tmp-' + process.pid
  writeFileSync(tmp, JSON.stringify(value, null, 2) + '\n', { mode: 0o600 })
  renameSync(tmp, file)
}

function read(file: string): Record<string, unknown> | undefined {
  try {
    const value: unknown = JSON.parse(readFileSync(file, 'utf8'))
    return isObject(value) ? value : undefined
  } catch {
    return undefined
  }
}

/** The machine document as it is on disk; undefined without a readable one. */
export function readMachine(dir: string): MachineRecord | undefined {
  const value = read(join(dir, 'machine.json'))
  if (!value) return undefined
  const record: MachineRecord = { ...value }
  if (typeof value['name'] === 'string') record.name = value['name']
  if (typeof value['hub'] === 'string') record.hub = value['hub']
  return record
}

/** Merge the gate's name into the document on disk (created when missing): `name` is written
 * only when the document has none, and every other key survives untouched. */
export function writeMachine(dir: string, owned: { name?: string }): MachineRecord {
  const file = join(dir, 'machine.json')
  const existing = read(file) ?? {}
  const next: Record<string, unknown> = { ...existing }
  if (typeof existing['name'] !== 'string' && owned.name !== undefined) next['name'] = owned.name
  write(file, next)
  return readMachine(dir) ?? {}
}

export function readHubPin(dir: string): HubPin | undefined {
  const value = read(join(dir, 'hub-pin.json'))
  if (!value || typeof value['hubWs'] !== 'string' || !value['hubWs']) return undefined
  return { hubWs: value['hubWs'], pinnedAt: typeof value['pinnedAt'] === 'number' ? value['pinnedAt'] : 0 }
}

/** The machine was removed from its Hub (machine_revoked): the pin and the device key go, so
 * the next join starts as a new machine (the contract; the Rust gate does the same). machine.json
 * stays: its name is the plugin's. */
export function forgetHub(dir: string): void {
  rmSync(join(dir, 'hub-pin.json'), { force: true })
  rmSync(join(dir, 'identity.json'), { force: true })
}

export function writeHubPin(dir: string, hubWs: string): HubPin {
  const pin = { hubWs, pinnedAt: Date.now() }
  write(join(dir, 'hub-pin.json'), pin)
  return pin
}
