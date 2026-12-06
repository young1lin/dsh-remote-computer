// RFC 6455 framing over a duplex stream: the handshake accept, the frame encoder and a reader
// that turns bytes into whole messages (fragmented ones reassembled). Node's global WebSocket
// cannot set the Cookie, Origin and Sec-WebSocket-Key headers the dial to DSH needs, so the
// upstream socket is node:http's upgrade plus this module; the fake Hub of the tests uses the
// same reader on its server side. Nothing here negotiates an extension: frames are never
// compressed, as the Rust gate dials DSH without permessage-deflate.
import { createHash } from 'node:crypto'

export const WS_GUID = '258EAFA5-E914-47DA-95CA-C5AB0DC85B11'

/** 1 text, 2 binary, 8 close, 9 ping, 10 pong; a continuation never surfaces (messages are whole). */
export type WsOpcode = 0x1 | 0x2 | 0x8 | 0x9 | 0xa

export interface WsMessage {
  opcode: WsOpcode
  payload: Uint8Array
}

/** One WebSocket message larger than this is a protocol fault (the Rust relay's 16 MiB limit). */
export const MAX_MESSAGE_BYTES = 16 * 1024 * 1024

/** The Sec-WebSocket-Accept of a Sec-WebSocket-Key (RFC 6455 section 1.3). */
export function acceptKey(key: string): string {
  return createHash('sha1').update(key + WS_GUID).digest('base64')
}

/** One frame: FIN set, no RSV bits, the opcode, the length in its shortest form, and a 32-bit
 * mask when asked for (a client masks what it sends, a server does not). */
export function encodeFrame(opcode: WsOpcode, payload: Uint8Array, mask: boolean): Uint8Array {
  const length = payload.byteLength
  let headerLength = 2
  if (length >= 65536) headerLength += 8
  else if (length >= 126) headerLength += 2
  if (mask) headerLength += 4
  const out = new Uint8Array(headerLength + length)
  const view = new DataView(out.buffer)
  out[0] = 0x80 | opcode
  let at = 1
  if (length >= 65536) {
    out[at++] = (mask ? 0x80 : 0) | 127
    view.setBigUint64(at, BigInt(length), false)
    at += 8
  } else if (length >= 126) {
    out[at++] = (mask ? 0x80 : 0) | 126
    view.setUint16(at, length, false)
    at += 2
  } else {
    out[at++] = (mask ? 0x80 : 0) | length
  }
  if (!mask) {
    out.set(payload, at)
    return out
  }
  const key = new Uint8Array(4)
  for (let i = 0; i < 4; i++) key[i] = Math.floor(Math.random() * 256)
  out.set(key, at)
  at += 4
  for (let i = 0; i < length; i++) out[at + i] = (payload[i] ?? 0) ^ (key[i % 4] ?? 0)
  return out
}

/** The close code and reason of a close frame's payload (RFC 6455 section 5.5.1). */
export function closePayload(code: number, reason: string): Uint8Array {
  const text = new TextEncoder().encode(reason).slice(0, 123)
  const out = new Uint8Array(2 + text.byteLength)
  new DataView(out.buffer).setUint16(0, code, false)
  out.set(text, 2)
  return out
}

export function parseClose(payload: Uint8Array): { code: number; reason: string } {
  if (payload.byteLength < 2) return { code: 1005, reason: '' }
  const code = new DataView(payload.buffer, payload.byteOffset, payload.byteLength).getUint16(0, false)
  return { code, reason: new TextDecoder().decode(payload.subarray(2)) }
}

function concat(parts: Uint8Array[]): Uint8Array {
  const whole = new Uint8Array(parts.reduce((sum, part) => sum + part.byteLength, 0))
  let at = 0
  for (const part of parts) {
    whole.set(part, at)
    at += part.byteLength
  }
  return whole
}

interface Taken {
  consumed: number
  /** null when the frame was a fragment of a message that is not whole yet. */
  message: WsMessage | null
}

/** Bytes to whole messages. Push whatever arrived; take the messages it completed. A protocol
 * fault throws: the caller drops the socket. */
export class FrameReader {
  private buffer: Uint8Array = new Uint8Array(0)
  private fragments: Uint8Array[] = []
  private fragmented: 0x1 | 0x2 | undefined
  private fragmentedSize = 0

  push(chunk: Uint8Array): WsMessage[] {
    this.buffer = this.buffer.byteLength === 0 ? chunk : concat([this.buffer, chunk])
    const out: WsMessage[] = []
    for (;;) {
      const taken = this.takeOne()
      if (taken === undefined) break
      this.buffer = this.buffer.subarray(taken.consumed)
      if (taken.message !== null) out.push(taken.message)
    }
    return out
  }

  private takeOne(): Taken | undefined {
    const bytes = this.buffer
    if (bytes.byteLength < 2) return undefined
    const first = bytes[0] ?? 0
    const second = bytes[1] ?? 0
    const fin = (first & 0x80) !== 0
    if ((first & 0x70) !== 0) throw new Error('a WebSocket frame with RSV bits set (no extension was agreed)')
    const opcode = first & 0x0f
    const masked = (second & 0x80) !== 0
    let length = second & 0x7f
    let at = 2
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
    if (length === 126) {
      if (bytes.byteLength < 4) return undefined
      length = view.getUint16(2, false)
      at = 4
    } else if (length === 127) {
      if (bytes.byteLength < 10) return undefined
      const big = view.getBigUint64(2, false)
      if (big > BigInt(MAX_MESSAGE_BYTES)) throw new Error('a WebSocket frame over 16 MiB')
      length = Number(big)
      at = 10
    }
    const maskLength = masked ? 4 : 0
    const total = at + maskLength + length
    if (bytes.byteLength < total) return undefined
    let payload = bytes.subarray(at + maskLength, total)
    if (masked) {
      const key = bytes.subarray(at, at + 4)
      const clear = new Uint8Array(length)
      for (let i = 0; i < length; i++) clear[i] = (payload[i] ?? 0) ^ (key[i % 4] ?? 0)
      payload = clear
    } else {
      payload = payload.slice()
    }
    return { consumed: total, message: this.deliver(fin, opcode, payload) }
  }

  private deliver(fin: boolean, opcode: number, payload: Uint8Array): WsMessage | null {
    if (opcode === 0x0) {
      if (this.fragmented === undefined) throw new Error('a continuation frame without a started message')
      return this.appendFragment(fin, payload)
    }
    if (opcode === 0x1 || opcode === 0x2) {
      if (fin) return { opcode, payload }
      this.fragments = []
      this.fragmented = opcode
      this.fragmentedSize = 0
      return this.appendFragment(false, payload)
    }
    if (opcode !== 0x8 && opcode !== 0x9 && opcode !== 0xa) throw new Error(`an unknown WebSocket opcode ${opcode}`)
    if (!fin) throw new Error('a fragmented control frame')
    if (payload.byteLength > 125) throw new Error('a control frame over 125 bytes')
    return { opcode, payload }
  }

  private appendFragment(fin: boolean, payload: Uint8Array): WsMessage | null {
    this.fragments.push(payload)
    this.fragmentedSize += payload.byteLength
    if (this.fragmentedSize > MAX_MESSAGE_BYTES) throw new Error('a WebSocket message over 16 MiB')
    if (!fin) return null
    const type = this.fragmented
    this.fragmented = undefined
    this.fragmentedSize = 0
    const whole = concat(this.fragments)
    this.fragments = []
    return { opcode: type as 0x1 | 0x2, payload: whole }
  }
}
