// The binary frame: one type byte, the stream id, the payload (the contract, "Binary frame
// format"), with encode, decode and the refusals. Port of crates/page-tunnel/src/frame.rs:
// decode validates every byte in a fixed order (length, type byte, limits when asked for,
// fixed payload length, stream id, UTF-8, JSON), never throws, and decode(encode(frame)) is
// the frame.
import { checkPayload, type LimitRefusal, type Limits } from './limits.js'
import { closeReasonJson, headerValues, openRequestJson, parseCloseReason, parseOpenRequest, parseResponseHead, responseHeadJson, type CloseReason, type OpenRequest, type ResponseHead } from './payload.js'
import { err, ok, type Result } from './result.js'

/** Bytes before the payload: one type byte and the four-byte stream id. */
export const HEADER_BYTES = 5

/** Bit 7 of the type byte: on data it marks a text WebSocket frame; on any other type it
 * makes the frame an unknown type. */
export const TEXT_BIT = 0x80

export type FrameType = 'open' | 'head' | 'data' | 'end' | 'close' | 'credit' | 'ping' | 'pong' | 'data-more'

/** Every type, in wire order. */
export const FRAME_TYPES: readonly FrameType[] = ['open', 'head', 'data', 'end', 'close', 'credit', 'ping', 'pong', 'data-more']

/** A stream id: 1..=2^32-1 on every frame but ping and pong, which carry 0. */
export type StreamId = number

export function isStreamId(id: number): boolean {
  return Number.isInteger(id) && id >= 1 && id <= 0xffff_ffff
}

/** One frame of the tunnel (the contract, "Binary frame format"). */
export type Frame =
  | { type: 'open'; stream: StreamId; request: OpenRequest }
  | { type: 'head'; stream: StreamId; head: ResponseHead }
  | { type: 'data'; stream: StreamId; text: boolean; payload: Uint8Array }
  /** Type 9, gate -> Hub: a piece of a WebSocket message whose remaining pieces follow; the
   * message ends with a `data` frame that gives its kind (the contract, 2026-12-07). */
  | { type: 'data-more'; stream: StreamId; payload: Uint8Array }
  | { type: 'end'; stream: StreamId }
  | { type: 'close'; stream: StreamId; reason: CloseReason }
  | { type: 'credit'; stream: StreamId; bytes: number }
  | { type: 'ping' }
  | { type: 'pong' }

/** The stream a frame belongs to; undefined for ping and pong. */
export function streamOf(frame: Frame): StreamId | undefined {
  return frame.type === 'ping' || frame.type === 'pong' ? undefined : frame.stream
}

/** Why decode refused a frame; `kind` is the stable code the vectors file spells. */
export type DecodeError =
  | { kind: 'too_short'; got: number }
  | { kind: 'unknown_type'; byte: number }
  | { kind: 'stream_id'; ty: FrameType; stream: number }
  | { kind: 'payload_length'; ty: FrameType; expected: number; got: number }
  | { kind: 'invalid_utf8'; ty: FrameType }
  | { kind: 'invalid_json'; ty: FrameType; message: string }
  | LimitRefusal

export function decodeErrorText(error: DecodeError): string {
  switch (error.kind) {
    case 'too_short':
      return `frame of ${error.got} byte(s) is shorter than the ${HEADER_BYTES}-byte header`
    case 'unknown_type':
      return `unknown frame type 0x${error.byte.toString(16).padStart(2, '0')}`
    case 'stream_id':
      return `${error.ty} frame carries stream id ${error.stream}: ping and pong carry 0, every other type a non-zero id`
    case 'payload_length':
      return `${error.ty} payload is ${error.got} byte(s), expected ${error.expected}`
    case 'invalid_utf8':
      return `${error.ty} payload is not UTF-8`
    case 'invalid_json':
      return `${error.ty} payload is not the contract's JSON: ${error.message}`
    case 'limit':
      return `${error.ty} payload is ${error.got} byte(s), over the limit of ${error.max}`
  }
}

/** What a type byte names: the type and, for data, whether the text bit is set. */
export function typeFromWireByte(byte: number): { type: FrameType; text: boolean } | undefined {
  switch (byte) {
    case 0x01:
      return { type: 'open', text: false }
    case 0x02:
      return { type: 'head', text: false }
    case 0x03:
      return { type: 'data', text: false }
    case 0x03 | TEXT_BIT:
      return { type: 'data', text: true }
    case 0x09:
      return { type: 'data-more', text: false }
    case 0x04:
      return { type: 'end', text: false }
    case 0x05:
      return { type: 'close', text: false }
    case 0x06:
      return { type: 'credit', text: false }
    case 0x07:
      return { type: 'ping', text: false }
    case 0x08:
      return { type: 'pong', text: false }
    default:
      return undefined
  }
}

function wireByte(type: FrameType, text: boolean): number {
  const base = FRAME_TYPES.indexOf(type) + 1
  return base | (text ? TEXT_BIT : 0)
}

const utf8 = new TextDecoder('utf-8', { fatal: true })

function bytesToUtf8(bytes: Uint8Array): string | undefined {
  try {
    return utf8.decode(bytes)
  } catch {
    return undefined
  }
}

/** Encode one frame: the type byte, the big-endian stream id (0 for ping and pong), the
 * payload. Infallible; the JSON payloads are compact with the contract's field order. */
export function encode(frame: Frame): Uint8Array {
  const type = frame.type
  const text = type === 'data' && frame.text
  const stream = streamOf(frame) ?? 0
  let payload: Uint8Array = new Uint8Array(0)
  switch (frame.type) {
    case 'open':
      payload = utf8Encode(openRequestJson(frame.request))
      break
    case 'head':
      payload = utf8Encode(responseHeadJson(frame.head))
      break
    case 'close':
      payload = utf8Encode(closeReasonJson(frame.reason))
      break
    case 'data':
    case 'data-more':
      payload = frame.payload
      break
    case 'credit':
      payload = new Uint8Array(4)
      new DataView(payload.buffer).setUint32(0, frame.bytes >>> 0, false)
      break
    default:
      break
  }
  const out = new Uint8Array(HEADER_BYTES + payload.byteLength)
  out[0] = wireByte(type, text)
  new DataView(out.buffer).setUint32(1, stream >>> 0, false)
  out.set(payload, HEADER_BYTES)
  return out
}

const utf8Encoder = new TextEncoder()
function utf8Encode(text: string): Uint8Array {
  return utf8Encoder.encode(text)
}

interface Header {
  type: FrameType
  text: boolean
  stream: number
  payload: Uint8Array
}

function split(bytes: Uint8Array): Result<Header, DecodeError> {
  if (bytes.byteLength < HEADER_BYTES) return err({ kind: 'too_short', got: bytes.byteLength })
  const byte = bytes[0] ?? 0
  const named = typeFromWireByte(byte)
  if (!named) return err({ kind: 'unknown_type', byte })
  const stream = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getUint32(1, false)
  return ok({ type: named.type, text: named.text, stream, payload: bytes.subarray(HEADER_BYTES) })
}

/** The header of a frame without judging its payload: the type, the text bit and the stream
 * id as written, for a receiver that must name the stream of a frame it is about to refuse. */
export function peek(bytes: Uint8Array): Result<{ type: FrameType; text: boolean; stream: number }, DecodeError> {
  const header = split(bytes)
  if (!header.ok) return header
  return ok({ type: header.value.type, text: header.value.text, stream: header.value.stream })
}

/** Decode one frame and validate every byte; never throws. */
export function decode(bytes: Uint8Array): Result<Frame, DecodeError> {
  const header = split(bytes)
  if (!header.ok) return header
  return decodePayload(header.value)
}

/** Decode under the negotiated limits: an open or head payload over maxHeaderBytes or a data
 * payload over maxDataBytes is refused before the payload is parsed. */
export function decodeWithLimits(bytes: Uint8Array, limits: Limits): Result<Frame, DecodeError> {
  const header = split(bytes)
  if (!header.ok) return header
  const within = checkPayload(limits, header.value.type, header.value.payload.byteLength)
  if (!within.ok) return within
  return decodePayload(header.value)
}

function decodePayload(header: Header): Result<Frame, DecodeError> {
  const { type, text, stream, payload } = header
  // The payload length of the fixed-size types, before anything is parsed.
  const expected = type === 'credit' ? 4 : type === 'end' || type === 'ping' || type === 'pong' ? 0 : undefined
  if (expected !== undefined && payload.byteLength !== expected) return err({ kind: 'payload_length', ty: type, expected, got: payload.byteLength })
  const streamId = (): Result<StreamId, DecodeError> => (isStreamId(stream) ? ok(stream) : err({ kind: 'stream_id', ty: type, stream }))
  switch (type) {
    case 'ping':
    case 'pong':
      return stream === 0 ? ok({ type }) : err({ kind: 'stream_id', ty: type, stream })
    case 'end': {
      const id = streamId()
      return id.ok ? ok({ type: 'end', stream: id.value }) : id
    }
    case 'credit': {
      const id = streamId()
      if (!id.ok) return id
      return ok({ type: 'credit', stream: id.value, bytes: new DataView(payload.buffer, payload.byteOffset, payload.byteLength).getUint32(0, false) })
    }
    case 'data': {
      const id = streamId()
      if (!id.ok) return id
      return ok({ type: 'data', stream: id.value, text, payload: payload.slice() })
    }
    case 'data-more': {
      const id = streamId()
      if (!id.ok) return id
      return ok({ type: 'data-more', stream: id.value, payload: payload.slice() })
    }
    case 'open':
    case 'head':
    case 'close': {
      const id = streamId()
      if (!id.ok) return id
      const text = bytesToUtf8(payload)
      if (text === undefined) return err({ kind: 'invalid_utf8', ty: type })
      if (type === 'open') {
        const request = parseOpenRequest(text)
        return request.ok ? ok({ type: 'open', stream: id.value, request: request.value }) : err({ kind: 'invalid_json', ty: type, message: request.error })
      }
      if (type === 'head') {
        const head = parseResponseHead(text)
        return head.ok ? ok({ type: 'head', stream: id.value, head: head.value }) : err({ kind: 'invalid_json', ty: type, message: head.error })
      }
      const reason = parseCloseReason(text)
      return reason.ok ? ok({ type: 'close', stream: id.value, reason: reason.value }) : err({ kind: 'invalid_json', ty: type, message: reason.error })
    }
  }
}

export { headerValues }
