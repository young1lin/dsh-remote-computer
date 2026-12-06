// The byte limits the Hub announces in tunnel-ready (the contract, "Streams", limits).
import type { FrameType } from './frame.js'
import { err, ok, type Result } from './result.js'

/** maxStreams is a count, not a payload limit, and stays with the stream table. */
export interface Limits {
  /** The most bytes an open or head payload (the header JSON) may take. */
  maxHeaderBytes: number
  /** The most bytes one data frame may carry. */
  maxDataBytes: number
}

export const DEFAULT_INITIAL_CREDIT = 1 << 20
export const DEFAULT_MAX_STREAMS = 256
export const DEFAULT_MAX_HEADER_BYTES = 64 * 1024
export const DEFAULT_MAX_DATA_BYTES = 1 << 20
export const DEFAULT_HEARTBEAT_MS = 15_000

export const DEFAULT_LIMITS: Limits = { maxHeaderBytes: DEFAULT_MAX_HEADER_BYTES, maxDataBytes: DEFAULT_MAX_DATA_BYTES }

export interface LimitRefusal {
  kind: 'limit'
  ty: FrameType
  max: number
  got: number
}

/** Whether a payload of len bytes of type ty is within the limits: open and head against
 * maxHeaderBytes, data against maxDataBytes; the other types always pass. */
export function checkPayload(limits: Limits, ty: FrameType, len: number): Result<void, LimitRefusal> {
  let max: number | undefined
  if (ty === 'open' || ty === 'head') max = limits.maxHeaderBytes
  else if (ty === 'data') max = limits.maxDataBytes
  else return ok(undefined)
  if (len > max) return err({ kind: 'limit', ty, max, got: len })
  return ok(undefined)
}
