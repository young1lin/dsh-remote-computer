// The text frames of the tunnel connection phase (the contract, "Connection"): the gate's
// machine announcement and the Hub's tunnel-ready answer. Port of crates/page-tunnel/src/connection.rs.
import { DEFAULT_HEARTBEAT_MS, DEFAULT_MAX_DATA_BYTES, DEFAULT_MAX_HEADER_BYTES, DEFAULT_MAX_STREAMS, type Limits } from './limits.js'
import type { Result } from './result.js'

/** The contract's name and version. */
export const VERSION = 'page-tunnel/0'

/** The capability a gate lists in its hello caps. */
export const CAPABILITY = 'drc.pagetunnel.v0'

/** The gate's machine announcement. */
export interface MachineMessage {
  t: 'machine'
  /** The gate's device key id; the Hub keeps one tunnel per id. */
  id: string
  /** The display name. */
  name: string
  /** Free JSON the page may show; never parsed by the Hub. */
  capabilities: unknown
}

/** The Hub's tunnel-ready: heartbeat and limits. */
export interface TunnelReady {
  t: 'tunnel-ready'
  /** The heartbeat interval in milliseconds. */
  heartbeatMs: number
  /** Concurrent streams per tunnel. */
  maxStreams: number
  /** Header JSON at most this many bytes. */
  maxHeaderBytes: number
  /** One data frame at most this many bytes. */
  maxDataBytes: number
  /** One WebSocket message at most this many bytes, its data-more pieces joined. Absent from a
   * Hub that predates the pieces: a gate that reads none never sends a data-more frame (such a
   * Hub closes the tunnel on an unknown type). */
  maxMessageBytes?: number
}

export type ConnectionMessage = MachineMessage | TunnelReady

export function machineMessage(id: string, name: string, capabilities: unknown): MachineMessage {
  return { t: 'machine', id, name, capabilities }
}

/** The Hub's answer with the contract's defaults. */
export function tunnelReady(): TunnelReady {
  return { t: 'tunnel-ready', heartbeatMs: DEFAULT_HEARTBEAT_MS, maxStreams: DEFAULT_MAX_STREAMS, maxHeaderBytes: DEFAULT_MAX_HEADER_BYTES, maxDataBytes: DEFAULT_MAX_DATA_BYTES }
}

/** The payload limits a tunnel-ready announced. */
export function limitsOf(ready: TunnelReady): Limits {
  return { maxHeaderBytes: ready.maxHeaderBytes, maxDataBytes: ready.maxDataBytes }
}

/** The most bytes one WebSocket message may take when the tunnel announced it: undefined for a
 * Hub that predates the data-more pieces, which then must never receive one. A malformed value
 * counts as absent: the gate stays on the safe side with a Hub it could not read. */
export function maxMessageBytesOf(ready: TunnelReady): number | undefined {
  return positive(ready.maxMessageBytes) ? ready.maxMessageBytes : undefined
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function positive(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value > 0 && value <= 0xffff_ffff
}

/** Parse a tunnel-ready (a machine announcement does not parse here: an unknown t is refused);
 * unknown fields are ignored. */
export function parseTunnelReady(value: unknown): Result<TunnelReady, string> {
  if (!isObject(value)) return { ok: false, error: 'not an object' }
  if (value['t'] !== 'tunnel-ready') return { ok: false, error: `t is not tunnel-ready` }
  if (!positive(value['heartbeatMs'])) return { ok: false, error: 'heartbeatMs must be a positive integer' }
  if (!positive(value['maxStreams'])) return { ok: false, error: 'maxStreams must be a positive integer' }
  if (!positive(value['maxHeaderBytes'])) return { ok: false, error: 'maxHeaderBytes must be a positive integer' }
  if (!positive(value['maxDataBytes'])) return { ok: false, error: 'maxDataBytes must be a positive integer' }
  const ready: TunnelReady = { t: 'tunnel-ready', heartbeatMs: value['heartbeatMs'], maxStreams: value['maxStreams'], maxHeaderBytes: value['maxHeaderBytes'], maxDataBytes: value['maxDataBytes'] }
  if (positive(value['maxMessageBytes'])) ready.maxMessageBytes = value['maxMessageBytes']
  return { ok: true, value: ready }
}

/** Parse a text frame of the connection phase: a machine announcement (for the Hub side of a
 * test) or a tunnel-ready. Unknown fields are ignored; an unknown t does not parse. */
export function parseConnectionMessage(text: string): Result<ConnectionMessage, string> {
  let value: unknown
  try {
    value = JSON.parse(text)
  } catch (error) {
    return { ok: false, error: `not JSON: ${(error as Error).message}` }
  }
  if (!isObject(value)) return { ok: false, error: 'not an object' }
  if (value['t'] === 'tunnel-ready') return parseTunnelReady(value)
  if (value['t'] === 'machine') {
    if (typeof value['id'] !== 'string') return { ok: false, error: 'id must be a string' }
    if (typeof value['name'] !== 'string') return { ok: false, error: 'name must be a string' }
    if (!('capabilities' in value)) return { ok: false, error: 'capabilities is required' }
    return { ok: true, value: { t: 'machine', id: value['id'], name: value['name'], capabilities: value['capabilities'] } }
  }
  return { ok: false, error: `unknown t: ${String(value['t'])}` }
}
