// The device key of this machine: <deviceKeyDir>/identity.json, the file the gate owns and the
// plugin only deletes on leave (packages/dsh-plugin/src/host/state-files.ts): a random dsh-<12 hex>
// id minted once and never derived from the name, with the Ed25519 signing secret of the hello
// credential as base64 signSk next to the X25519 dhSk. The gate reads it, creates it when missing,
// and adds the keys to an older file that has none, so a plugin and a gate on one machine share
// one identity.
import { randomBytes } from 'node:crypto'
import { mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { createDeviceKeys, fromBase64, signingPublicKey, toBase64 } from '@dsh-remote-computer/client-ts/shared/keys'

export interface DeviceKey {
  deviceId: string
  /** The 32-byte Ed25519 signing secret; the hello credential is built from it. */
  signSk: Uint8Array
  /** Its 32-byte public key (the hello's `auth.pub`; the matching code of a join binds it). */
  signPk: Uint8Array
  file: string
}

interface IdentityFile {
  version: 1
  deviceId: string
  createdAt: number
  updatedAt: number
  deviceName?: string
  [key: string]: unknown
}

const DEVICE_ID = /^dsh-[0-9a-f]{12}$/

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function signingKeyOf(data: Record<string, unknown>): Uint8Array | undefined {
  const text = data['signSk']
  if (typeof text !== 'string') return undefined
  try {
    const bytes = fromBase64(text)
    return bytes.byteLength === 32 ? bytes : undefined
  } catch {
    return undefined
  }
}

function write(file: string, data: IdentityFile): void {
  const tmp = file + '.tmp-' + process.pid
  writeFileSync(tmp, JSON.stringify(data, null, 2) + '\n', { mode: 0o600 })
  renameSync(tmp, file)
}

/** Load the identity, or create it: the directory is made when missing, a file without a valid
 * device id is replaced by a fresh one (the old file is kept as identity.json.invalid-<ts>), a
 * file without keys gains them. Nothing is logged here; the caller reports the path. */
export function loadOrCreateDeviceKey(dir: string): DeviceKey {
  mkdirSync(dir, { recursive: true })
  const file = join(dir, 'identity.json')
  let data: IdentityFile | undefined
  try {
    const parsed: unknown = JSON.parse(readFileSync(file, 'utf8'))
    if (isObject(parsed) && typeof parsed['deviceId'] === 'string' && DEVICE_ID.test(parsed['deviceId'])) {
      data = { ...(parsed as IdentityFile), version: 1, createdAt: typeof parsed['createdAt'] === 'number' ? parsed['createdAt'] : Date.now(), updatedAt: typeof parsed['updatedAt'] === 'number' ? parsed['updatedAt'] : Date.now() }
    } else if (parsed !== undefined && parsed !== null) {
      renameSync(file, file + '.invalid-' + Date.now())
    }
  } catch (error) {
    if ((error as { code?: unknown }).code !== 'ENOENT') renameSync(file, file + '.invalid-' + Date.now())
  }
  const now = Date.now()
  if (data === undefined) {
    data = { version: 1, deviceId: 'dsh-' + randomBytes(6).toString('hex'), createdAt: now, updatedAt: now }
  }
  let signSk = signingKeyOf(data)
  if (signSk === undefined) {
    const keys = createDeviceKeys()
    signSk = keys.signSk
    data = { ...data, signSk: toBase64(keys.signSk), dhSk: toBase64(keys.dhSk), updatedAt: now }
  }
  write(file, data)
  return { deviceId: data.deviceId, signSk, signPk: signingPublicKey(signSk), file }
}

/** The device id of a file as it is, without touching it (tests and the status page). */
export function readDeviceId(dir: string): string | undefined {
  try {
    const parsed: unknown = JSON.parse(readFileSync(join(dir, 'identity.json'), 'utf8'))
    return isObject(parsed) && typeof parsed['deviceId'] === 'string' ? parsed['deviceId'] : undefined
  } catch {
    return undefined
  }
}
