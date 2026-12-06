// The JSON payloads of open, head and close (protocol/page-tunnel-v0.md, "Binary frame format").
// Every field the contract names is required on the wire; a decoder ignores fields it does not
// know, so a later optional field is not a breaking change, but a missing or mis-typed one is.
// The shape checks are hand written like the Rust serde model: the first wrong member names the
// refusal, and nothing recurses into a value it does not need.

import type { Result } from './result.js'

/** The headers of an open or a head, in wire order: [["name","value"],...]; a name may repeat. */
export type Headers = [string, string][]

/** The open payload: one request the browser made, as the Hub hands it to the gate. */
export interface OpenRequest {
  /** The method as the browser sent it (GET, POST, ...). */
  method: string
  /** Path and query only (/api/x?y=1), never an absolute URL; there is no body here. */
  path: string
  /** The request headers in order; a WebSocket upgrade is an open carrying upgrade: websocket. */
  headers: Headers
}

/** The head payload: the status and headers of the gate's answer; 101 for a WebSocket upgrade. */
export interface ResponseHead {
  /** The HTTP status as the gate saw it from DSH. */
  status: number
  /** The response headers in order; the gate has already dropped set-cookie. */
  headers: Headers
}

/** Why a stream is closed (the contract's close payload). */
export type CloseCode = 'revoked' | 'aborted' | 'limit' | 'upstream_error'

/** Every code, in the contract's order. */
export const CLOSE_CODES: readonly CloseCode[] = ['revoked', 'aborted', 'limit', 'upstream_error']

/** The close payload. */
export interface CloseReason {
  code: CloseCode
  /** A short human-readable explanation; never a secret. */
  message: string
}

export function closeReason(code: CloseCode, message: string): CloseReason {
  return { code, message }
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** The headers member: an array of pairs of two strings, or a refusal that names the fault. */
function parseHeaders(value: unknown, at: string): Result<Headers, string> {
  if (!Array.isArray(value)) return { ok: false, error: `${at} is not an array` }
  const pairs: Headers = []
  for (const pair of value) {
    if (!Array.isArray(pair) || pair.length !== 2 || typeof pair[0] !== 'string' || typeof pair[1] !== 'string') {
      return { ok: false, error: `${at} holds a member that is not a [name, value] pair of two strings` }
    }
    pairs.push([pair[0], pair[1]])
  }
  return { ok: true, value: pairs }
}

/** Parse an open payload; unknown fields are ignored. */
export function parseOpenRequest(text: string): Result<OpenRequest, string> {
  let value: unknown
  try {
    value = JSON.parse(text)
  } catch (error) {
    return { ok: false, error: `not JSON: ${(error as Error).message}` }
  }
  if (!isObject(value)) return { ok: false, error: 'expected an object' }
  if (typeof value['method'] !== 'string') return { ok: false, error: 'method must be a string' }
  if (typeof value['path'] !== 'string') return { ok: false, error: 'path must be a string' }
  const headers = parseHeaders(value['headers'], 'headers')
  if (!headers.ok) return headers
  return { ok: true, value: { method: value['method'], path: value['path'], headers: headers.value } }
}

/** Parse a head payload; the status is a u16 (an integer from 0 to 65535). */
export function parseResponseHead(text: string): Result<ResponseHead, string> {
  let value: unknown
  try {
    value = JSON.parse(text)
  } catch (error) {
    return { ok: false, error: `not JSON: ${(error as Error).message}` }
  }
  if (!isObject(value)) return { ok: false, error: 'expected an object' }
  const status = value['status']
  if (typeof status !== 'number' || !Number.isInteger(status) || status < 0 || status > 65535) return { ok: false, error: 'status must be an integer from 0 to 65535' }
  const headers = parseHeaders(value['headers'], 'headers')
  if (!headers.ok) return headers
  return { ok: true, value: { status, headers: headers.value } }
}

/** Parse a close payload; the code set is closed. */
export function parseCloseReason(text: string): Result<CloseReason, string> {
  let value: unknown
  try {
    value = JSON.parse(text)
  } catch (error) {
    return { ok: false, error: `not JSON: ${(error as Error).message}` }
  }
  if (!isObject(value)) return { ok: false, error: 'expected an object' }
  const code = value['code']
  if (typeof code !== 'string' || !(CLOSE_CODES as readonly string[]).includes(code)) return { ok: false, error: 'code must be one of revoked, aborted, limit, upstream_error' }
  if (typeof value['message'] !== 'string') return { ok: false, error: 'message must be a string' }
  return { ok: true, value: { code: code as CloseCode, message: value['message'] } }
}

/** The values of every header named `name`, in order, compared case-insensitively like HTTP
 * field names. */
export function headerValues(headers: Headers, name: string): string[] {
  const lower = name.toLowerCase()
  const out: string[] = []
  for (const [field, value] of headers) if (field.toLowerCase() === lower) out.push(value)
  return out
}

/** The compact JSON of a payload with the contract's field order (what encode writes). */
export function openRequestJson(request: OpenRequest): string {
  return JSON.stringify({ method: request.method, path: request.path, headers: request.headers.map((pair) => [pair[0], pair[1]]) })
}

export function responseHeadJson(head: ResponseHead): string {
  return JSON.stringify({ status: head.status, headers: head.headers.map((pair) => [pair[0], pair[1]]) })
}

export function closeReasonJson(reason: CloseReason): string {
  return JSON.stringify({ code: reason.code, message: reason.message })
}
